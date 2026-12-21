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

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack_partial_7", rt_spec = "templates/compute_rack_partial_7" *)
module template_compute_rack_partial_7 #(
    parameter COUNT_0 = 7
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

(* rt_kind = "rack", rt_spec = "node_bcf7ffcf316d" *)
module rack_node_bcf7ffcf316d();
  (* rt_role = "template" *)
  template_group_switch_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_709014850686" *)
module row_node_709014850686 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_efa7de2b9f9d" *)
module row_node_efa7de2b9f9d #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_24ec1028c129" *)
module row_node_24ec1028c129 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_954de2705f88" *)
module row_node_954de2705f88 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_e8ea9739eacb" *)
module row_node_e8ea9739eacb #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_29c768cf9ee8" *)
module row_node_29c768cf9ee8 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_cb9aadb76ed0" *)
module row_node_cb9aadb76ed0 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_4f51f4f4c5d1" *)
module row_node_4f51f4f4c5d1 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_0ff18df49455" *)
module row_node_0ff18df49455 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_523dd28a0234" *)
module row_node_523dd28a0234 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_02d0e0e63035" *)
module rack_node_02d0e0e63035();
  (* rt_role = "template" *)
  template_compute_rack_partial_7 contents();
endmodule

(* rt_kind = "row", rt_spec = "node_00fa53586fa4" *)
module row_node_00fa53586fa4 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_2d239782a036" *)
module row_node_2d239782a036 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_72dbbdff1788" *)
module row_node_72dbbdff1788 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7ec1d9e2f5bd" *)
module row_node_7ec1d9e2f5bd #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_fa8fc4b695a5" *)
module row_node_fa8fc4b695a5 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b880819cb113" *)
module row_node_b880819cb113 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ce3878037217" *)
module row_node_ce3878037217 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_5645dca84b62" *)
module row_node_5645dca84b62 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_3b8a5f3783eb" *)
module row_node_3b8a5f3783eb #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_60b34487af1c" *)
module row_node_60b34487af1c #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_6904d0e73995" *)
module row_node_6904d0e73995 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_0b795cb7cb5a" *)
module row_node_0b795cb7cb5a #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a1d241e9bc23" *)
module row_node_a1d241e9bc23 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_68f8034ef8ac" *)
module row_node_68f8034ef8ac #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_eec1abb110d9" *)
module row_node_eec1abb110d9 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_2eb2eab967e4" *)
module row_node_2eb2eab967e4 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_21311b88adaa" *)
module row_node_21311b88adaa #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_9cb5994e509c" *)
module row_node_9cb5994e509c #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ada8284be037" *)
module row_node_ada8284be037 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7e8217030c72" *)
module row_node_7e8217030c72 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_f6e9dad9fac2" *)
module row_node_f6e9dad9fac2 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_76b8bb19ffb4" *)
module row_node_76b8bb19ffb4 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_3fb39f5d5d3c" *)
module row_node_3fb39f5d5d3c #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_246767132c5f" *)
module row_node_246767132c5f #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_46974752b58f" *)
module row_node_46974752b58f #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_1b555833135f" *)
module row_node_1b555833135f #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_136ef95e3398" *)
module row_node_136ef95e3398 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_9ab5883a77de" *)
module row_node_9ab5883a77de #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_c5bf2c0fb25a" *)
module row_node_c5bf2c0fb25a #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_6d8300730348" *)
module row_node_6d8300730348 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_6c7adc9c8636" *)
module row_node_6c7adc9c8636 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_f4d67f9df2ee" *)
module row_node_f4d67f9df2ee #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a5133e3ff922" *)
module row_node_a5133e3ff922 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_f59535f96ef6" *)
module row_node_f59535f96ef6 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ea689dd31aae" *)
module row_node_ea689dd31aae #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7720e203204d" *)
module row_node_7720e203204d #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b3634c044703" *)
module row_node_b3634c044703 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_5b9fcfb7dbc9" *)
module row_node_5b9fcfb7dbc9 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_2900c34ccac3" *)
module row_node_2900c34ccac3 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_34ab6d12a920" *)
module row_node_34ab6d12a920 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_55fc96685f02" *)
module row_node_55fc96685f02 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_04cd5fdf0a37" *)
module row_node_04cd5fdf0a37 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b4250a95375c" *)
module row_node_b4250a95375c #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_9e8ba684eb4a" *)
module row_node_9e8ba684eb4a #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7c7e57a99c5c" *)
module row_node_7c7e57a99c5c #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_376070daf9e9" *)
module row_node_376070daf9e9 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7af5fb5c5ad9" *)
module row_node_7af5fb5c5ad9 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_753be8b3ef22" *)
module row_node_753be8b3ef22 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a1094d0864f4" *)
module row_node_a1094d0864f4 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_0c01ed656a42" *)
module row_node_0c01ed656a42 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_8a0efb413332" *)
module row_node_8a0efb413332 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_d7b0343978af" *)
module row_node_d7b0343978af #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_76eec1a13013" *)
module row_node_76eec1a13013 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_c20fa9be68be" *)
module row_node_c20fa9be68be #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_6a4600fa3ffc" *)
module row_node_6a4600fa3ffc #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_cda6c05315ed" *)
module row_node_cda6c05315ed #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_21de58a86469" *)
module row_node_21de58a86469 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_19551c837296" *)
module row_node_19551c837296 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b8bd5c2dec93" *)
module row_node_b8bd5c2dec93 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_decad2f9c1cd" *)
module row_node_decad2f9c1cd #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_71e8958ace2a" *)
module row_node_71e8958ace2a #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_374ebb328c0b" *)
module row_node_374ebb328c0b #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_04bf9b865bf7" *)
module row_node_04bf9b865bf7 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_07c7c5ca11be" *)
module row_node_07c7c5ca11be #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_02d0e0e63035 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_8a45cba53ed9" *)
module hall_node_8a45cba53ed9();
  (* rt_role = "node", rt_order = 0, rt_name = "GROUP_0", rt_count = "null" *)
  row_node_709014850686 n0_GROUP_0();
  (* rt_role = "node", rt_order = 1, rt_name = "GROUP_1", rt_count = "null" *)
  row_node_efa7de2b9f9d n1_GROUP_1();
  (* rt_role = "node", rt_order = 2, rt_name = "GROUP_2", rt_count = "null" *)
  row_node_24ec1028c129 n2_GROUP_2();
  (* rt_role = "node", rt_order = 3, rt_name = "GROUP_3", rt_count = "null" *)
  row_node_954de2705f88 n3_GROUP_3();
  (* rt_role = "node", rt_order = 4, rt_name = "GROUP_4", rt_count = "null" *)
  row_node_e8ea9739eacb n4_GROUP_4();
  (* rt_role = "node", rt_order = 5, rt_name = "GROUP_5", rt_count = "null" *)
  row_node_29c768cf9ee8 n5_GROUP_5();
  (* rt_role = "node", rt_order = 6, rt_name = "GROUP_6", rt_count = "null" *)
  row_node_cb9aadb76ed0 n6_GROUP_6();
  (* rt_role = "node", rt_order = 7, rt_name = "GROUP_7", rt_count = "null" *)
  row_node_4f51f4f4c5d1 n7_GROUP_7();
  (* rt_role = "node", rt_order = 8, rt_name = "GROUP_8", rt_count = "null" *)
  row_node_0ff18df49455 n8_GROUP_8();
  (* rt_role = "node", rt_order = 9, rt_name = "GROUP_9", rt_count = "null" *)
  row_node_523dd28a0234 n9_GROUP_9();
  (* rt_role = "node", rt_order = 10, rt_name = "GROUP_10", rt_count = "null" *)
  row_node_00fa53586fa4 n10_GROUP_10();
  (* rt_role = "node", rt_order = 11, rt_name = "GROUP_11", rt_count = "null" *)
  row_node_2d239782a036 n11_GROUP_11();
  (* rt_role = "node", rt_order = 12, rt_name = "GROUP_12", rt_count = "null" *)
  row_node_72dbbdff1788 n12_GROUP_12();
  (* rt_role = "node", rt_order = 13, rt_name = "GROUP_13", rt_count = "null" *)
  row_node_7ec1d9e2f5bd n13_GROUP_13();
  (* rt_role = "node", rt_order = 14, rt_name = "GROUP_14", rt_count = "null" *)
  row_node_fa8fc4b695a5 n14_GROUP_14();
  (* rt_role = "node", rt_order = 15, rt_name = "GROUP_15", rt_count = "null" *)
  row_node_b880819cb113 n15_GROUP_15();
  (* rt_role = "node", rt_order = 16, rt_name = "GROUP_16", rt_count = "null" *)
  row_node_ce3878037217 n16_GROUP_16();
  (* rt_role = "node", rt_order = 17, rt_name = "GROUP_17", rt_count = "null" *)
  row_node_5645dca84b62 n17_GROUP_17();
  (* rt_role = "node", rt_order = 18, rt_name = "GROUP_18", rt_count = "null" *)
  row_node_3b8a5f3783eb n18_GROUP_18();
  (* rt_role = "node", rt_order = 19, rt_name = "GROUP_19", rt_count = "null" *)
  row_node_60b34487af1c n19_GROUP_19();
  (* rt_role = "node", rt_order = 20, rt_name = "GROUP_20", rt_count = "null" *)
  row_node_6904d0e73995 n20_GROUP_20();
  (* rt_role = "node", rt_order = 21, rt_name = "GROUP_21", rt_count = "null" *)
  row_node_0b795cb7cb5a n21_GROUP_21();
  (* rt_role = "node", rt_order = 22, rt_name = "GROUP_22", rt_count = "null" *)
  row_node_a1d241e9bc23 n22_GROUP_22();
  (* rt_role = "node", rt_order = 23, rt_name = "GROUP_23", rt_count = "null" *)
  row_node_68f8034ef8ac n23_GROUP_23();
  (* rt_role = "node", rt_order = 24, rt_name = "GROUP_24", rt_count = "null" *)
  row_node_eec1abb110d9 n24_GROUP_24();
  (* rt_role = "node", rt_order = 25, rt_name = "GROUP_25", rt_count = "null" *)
  row_node_2eb2eab967e4 n25_GROUP_25();
  (* rt_role = "node", rt_order = 26, rt_name = "GROUP_26", rt_count = "null" *)
  row_node_21311b88adaa n26_GROUP_26();
  (* rt_role = "node", rt_order = 27, rt_name = "GROUP_27", rt_count = "null" *)
  row_node_9cb5994e509c n27_GROUP_27();
  (* rt_role = "node", rt_order = 28, rt_name = "GROUP_28", rt_count = "null" *)
  row_node_ada8284be037 n28_GROUP_28();
  (* rt_role = "node", rt_order = 29, rt_name = "GROUP_29", rt_count = "null" *)
  row_node_7e8217030c72 n29_GROUP_29();
  (* rt_role = "node", rt_order = 30, rt_name = "GROUP_30", rt_count = "null" *)
  row_node_f6e9dad9fac2 n30_GROUP_30();
  (* rt_role = "node", rt_order = 31, rt_name = "GROUP_31", rt_count = "null" *)
  row_node_76b8bb19ffb4 n31_GROUP_31();
  (* rt_role = "node", rt_order = 32, rt_name = "GROUP_32", rt_count = "null" *)
  row_node_3fb39f5d5d3c n32_GROUP_32();
  (* rt_role = "node", rt_order = 33, rt_name = "GROUP_33", rt_count = "null" *)
  row_node_246767132c5f n33_GROUP_33();
  (* rt_role = "node", rt_order = 34, rt_name = "GROUP_34", rt_count = "null" *)
  row_node_46974752b58f n34_GROUP_34();
  (* rt_role = "node", rt_order = 35, rt_name = "GROUP_35", rt_count = "null" *)
  row_node_1b555833135f n35_GROUP_35();
  (* rt_role = "node", rt_order = 36, rt_name = "GROUP_36", rt_count = "null" *)
  row_node_136ef95e3398 n36_GROUP_36();
  (* rt_role = "node", rt_order = 37, rt_name = "GROUP_37", rt_count = "null" *)
  row_node_9ab5883a77de n37_GROUP_37();
  (* rt_role = "node", rt_order = 38, rt_name = "GROUP_38", rt_count = "null" *)
  row_node_c5bf2c0fb25a n38_GROUP_38();
  (* rt_role = "node", rt_order = 39, rt_name = "GROUP_39", rt_count = "null" *)
  row_node_6d8300730348 n39_GROUP_39();
  (* rt_role = "node", rt_order = 40, rt_name = "GROUP_40", rt_count = "null" *)
  row_node_6c7adc9c8636 n40_GROUP_40();
  (* rt_role = "node", rt_order = 41, rt_name = "GROUP_41", rt_count = "null" *)
  row_node_f4d67f9df2ee n41_GROUP_41();
  (* rt_role = "node", rt_order = 42, rt_name = "GROUP_42", rt_count = "null" *)
  row_node_a5133e3ff922 n42_GROUP_42();
  (* rt_role = "node", rt_order = 43, rt_name = "GROUP_43", rt_count = "null" *)
  row_node_f59535f96ef6 n43_GROUP_43();
  (* rt_role = "node", rt_order = 44, rt_name = "GROUP_44", rt_count = "null" *)
  row_node_ea689dd31aae n44_GROUP_44();
  (* rt_role = "node", rt_order = 45, rt_name = "GROUP_45", rt_count = "null" *)
  row_node_7720e203204d n45_GROUP_45();
  (* rt_role = "node", rt_order = 46, rt_name = "GROUP_46", rt_count = "null" *)
  row_node_b3634c044703 n46_GROUP_46();
  (* rt_role = "node", rt_order = 47, rt_name = "GROUP_47", rt_count = "null" *)
  row_node_5b9fcfb7dbc9 n47_GROUP_47();
  (* rt_role = "node", rt_order = 48, rt_name = "GROUP_48", rt_count = "null" *)
  row_node_2900c34ccac3 n48_GROUP_48();
  (* rt_role = "node", rt_order = 49, rt_name = "GROUP_49", rt_count = "null" *)
  row_node_34ab6d12a920 n49_GROUP_49();
  (* rt_role = "node", rt_order = 50, rt_name = "GROUP_50", rt_count = "null" *)
  row_node_55fc96685f02 n50_GROUP_50();
  (* rt_role = "node", rt_order = 51, rt_name = "GROUP_51", rt_count = "null" *)
  row_node_04cd5fdf0a37 n51_GROUP_51();
  (* rt_role = "node", rt_order = 52, rt_name = "GROUP_52", rt_count = "null" *)
  row_node_b4250a95375c n52_GROUP_52();
  (* rt_role = "node", rt_order = 53, rt_name = "GROUP_53", rt_count = "null" *)
  row_node_9e8ba684eb4a n53_GROUP_53();
  (* rt_role = "node", rt_order = 54, rt_name = "GROUP_54", rt_count = "null" *)
  row_node_7c7e57a99c5c n54_GROUP_54();
  (* rt_role = "node", rt_order = 55, rt_name = "GROUP_55", rt_count = "null" *)
  row_node_376070daf9e9 n55_GROUP_55();
  (* rt_role = "node", rt_order = 56, rt_name = "GROUP_56", rt_count = "null" *)
  row_node_7af5fb5c5ad9 n56_GROUP_56();
  (* rt_role = "node", rt_order = 57, rt_name = "GROUP_57", rt_count = "null" *)
  row_node_753be8b3ef22 n57_GROUP_57();
  (* rt_role = "node", rt_order = 58, rt_name = "GROUP_58", rt_count = "null" *)
  row_node_a1094d0864f4 n58_GROUP_58();
  (* rt_role = "node", rt_order = 59, rt_name = "GROUP_59", rt_count = "null" *)
  row_node_0c01ed656a42 n59_GROUP_59();
  (* rt_role = "node", rt_order = 60, rt_name = "GROUP_60", rt_count = "null" *)
  row_node_8a0efb413332 n60_GROUP_60();
  (* rt_role = "node", rt_order = 61, rt_name = "GROUP_61", rt_count = "null" *)
  row_node_d7b0343978af n61_GROUP_61();
  (* rt_role = "node", rt_order = 62, rt_name = "GROUP_62", rt_count = "null" *)
  row_node_76eec1a13013 n62_GROUP_62();
  (* rt_role = "node", rt_order = 63, rt_name = "GROUP_63", rt_count = "null" *)
  row_node_c20fa9be68be n63_GROUP_63();
  (* rt_role = "node", rt_order = 64, rt_name = "GROUP_64", rt_count = "null" *)
  row_node_6a4600fa3ffc n64_GROUP_64();
  (* rt_role = "node", rt_order = 65, rt_name = "GROUP_65", rt_count = "null" *)
  row_node_cda6c05315ed n65_GROUP_65();
  (* rt_role = "node", rt_order = 66, rt_name = "GROUP_66", rt_count = "null" *)
  row_node_21de58a86469 n66_GROUP_66();
  (* rt_role = "node", rt_order = 67, rt_name = "GROUP_67", rt_count = "null" *)
  row_node_19551c837296 n67_GROUP_67();
  (* rt_role = "node", rt_order = 68, rt_name = "GROUP_68", rt_count = "null" *)
  row_node_b8bd5c2dec93 n68_GROUP_68();
  (* rt_role = "node", rt_order = 69, rt_name = "GROUP_69", rt_count = "null" *)
  row_node_decad2f9c1cd n69_GROUP_69();
  (* rt_role = "node", rt_order = 70, rt_name = "GROUP_70", rt_count = "null" *)
  row_node_71e8958ace2a n70_GROUP_70();
  (* rt_role = "node", rt_order = 71, rt_name = "GROUP_71", rt_count = "null" *)
  row_node_374ebb328c0b n71_GROUP_71();
  (* rt_role = "node", rt_order = 72, rt_name = "GROUP_72", rt_count = "null" *)
  row_node_04bf9b865bf7 n72_GROUP_72();
  (* rt_role = "node", rt_order = 73, rt_name = "GROUP_73", rt_count = "null" *)
  row_node_07c7c5ca11be n73_GROUP_73();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_646c49719cbb" *)
module datacenter_node_646c49719cbb();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_8a45cba53ed9 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_646c49719cbb n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_compute_rack_partial_7 definition_1();
  (* rt_role = "definition" *)
  template_group_switch_rack definition_2();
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
  (* rt_role = "connection", rt_spec = "connection_24", rt_order = 24, rt_name = "inter-group-0-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_24();
  (* rt_role = "connection", rt_spec = "connection_25", rt_order = 25, rt_name = "inter-group-0-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_25();
  (* rt_role = "connection", rt_spec = "connection_26", rt_order = 26, rt_name = "inter-group-0-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_26();
  (* rt_role = "connection", rt_spec = "connection_27", rt_order = 27, rt_name = "inter-group-0-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_27();
  (* rt_role = "connection", rt_spec = "connection_28", rt_order = 28, rt_name = "inter-group-0-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_28();
  (* rt_role = "connection", rt_spec = "connection_29", rt_order = 29, rt_name = "inter-group-0-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_29();
  (* rt_role = "connection", rt_spec = "connection_30", rt_order = 30, rt_name = "inter-group-0-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_30();
  (* rt_role = "connection", rt_spec = "connection_31", rt_order = 31, rt_name = "inter-group-0-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_31();
  (* rt_role = "connection", rt_spec = "connection_32", rt_order = 32, rt_name = "inter-group-0-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_32();
  (* rt_role = "connection", rt_spec = "connection_33", rt_order = 33, rt_name = "inter-group-0-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_33();
  (* rt_role = "connection", rt_spec = "connection_34", rt_order = 34, rt_name = "inter-group-0-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_34();
  (* rt_role = "connection", rt_spec = "connection_35", rt_order = 35, rt_name = "inter-group-0-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_35();
  (* rt_role = "connection", rt_spec = "connection_36", rt_order = 36, rt_name = "inter-group-0-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_36();
  (* rt_role = "connection", rt_spec = "connection_37", rt_order = 37, rt_name = "inter-group-0-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_37();
  (* rt_role = "connection", rt_spec = "connection_38", rt_order = 38, rt_name = "inter-group-0-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_38();
  (* rt_role = "connection", rt_spec = "connection_39", rt_order = 39, rt_name = "inter-group-0-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_39();
  (* rt_role = "connection", rt_spec = "connection_40", rt_order = 40, rt_name = "inter-group-0-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_40();
  (* rt_role = "connection", rt_spec = "connection_41", rt_order = 41, rt_name = "inter-group-0-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_41();
  (* rt_role = "connection", rt_spec = "connection_42", rt_order = 42, rt_name = "inter-group-0-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_42();
  (* rt_role = "connection", rt_spec = "connection_43", rt_order = 43, rt_name = "inter-group-0-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_43();
  (* rt_role = "connection", rt_spec = "connection_44", rt_order = 44, rt_name = "inter-group-0-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_44();
  (* rt_role = "connection", rt_spec = "connection_45", rt_order = 45, rt_name = "inter-group-0-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_45();
  (* rt_role = "connection", rt_spec = "connection_46", rt_order = 46, rt_name = "inter-group-0-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_46();
  (* rt_role = "connection", rt_spec = "connection_47", rt_order = 47, rt_name = "inter-group-0-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_47();
  (* rt_role = "connection", rt_spec = "connection_48", rt_order = 48, rt_name = "inter-group-0-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_48();
  (* rt_role = "connection", rt_spec = "connection_49", rt_order = 49, rt_name = "inter-group-0-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_49();
  (* rt_role = "connection", rt_spec = "connection_50", rt_order = 50, rt_name = "inter-group-0-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_50();
  (* rt_role = "connection", rt_spec = "connection_51", rt_order = 51, rt_name = "inter-group-0-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_51();
  (* rt_role = "connection", rt_spec = "connection_52", rt_order = 52, rt_name = "inter-group-0-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_52();
  (* rt_role = "connection", rt_spec = "connection_53", rt_order = 53, rt_name = "inter-group-0-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_53();
  (* rt_role = "connection", rt_spec = "connection_54", rt_order = 54, rt_name = "inter-group-0-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_54();
  (* rt_role = "connection", rt_spec = "connection_55", rt_order = 55, rt_name = "inter-group-0-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_55();
  (* rt_role = "connection", rt_spec = "connection_56", rt_order = 56, rt_name = "inter-group-0-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_56();
  (* rt_role = "connection", rt_spec = "connection_57", rt_order = 57, rt_name = "inter-group-0-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_57();
  (* rt_role = "connection", rt_spec = "connection_58", rt_order = 58, rt_name = "inter-group-0-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_58();
  (* rt_role = "connection", rt_spec = "connection_59", rt_order = 59, rt_name = "inter-group-0-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_59();
  (* rt_role = "connection", rt_spec = "connection_60", rt_order = 60, rt_name = "inter-group-0-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_60();
  (* rt_role = "connection", rt_spec = "connection_61", rt_order = 61, rt_name = "inter-group-0-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_61();
  (* rt_role = "connection", rt_spec = "connection_62", rt_order = 62, rt_name = "inter-group-0-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_62();
  (* rt_role = "connection", rt_spec = "connection_63", rt_order = 63, rt_name = "inter-group-0-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_63();
  (* rt_role = "connection", rt_spec = "connection_64", rt_order = 64, rt_name = "inter-group-0-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_64();
  (* rt_role = "connection", rt_spec = "connection_65", rt_order = 65, rt_name = "inter-group-0-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_65();
  (* rt_role = "connection", rt_spec = "connection_66", rt_order = 66, rt_name = "inter-group-0-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_66();
  (* rt_role = "connection", rt_spec = "connection_67", rt_order = 67, rt_name = "inter-group-0-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_67();
  (* rt_role = "connection", rt_spec = "connection_68", rt_order = 68, rt_name = "inter-group-0-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_68();
  (* rt_role = "connection", rt_spec = "connection_69", rt_order = 69, rt_name = "inter-group-0-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_69();
  (* rt_role = "connection", rt_spec = "connection_70", rt_order = 70, rt_name = "inter-group-0-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_70();
  (* rt_role = "connection", rt_spec = "connection_71", rt_order = 71, rt_name = "inter-group-0-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_71();
  (* rt_role = "connection", rt_spec = "connection_72", rt_order = 72, rt_name = "inter-group-0-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_72();
  (* rt_role = "connection", rt_spec = "connection_73", rt_order = 73, rt_name = "inter-group-0-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_73();
  (* rt_role = "connection", rt_spec = "connection_74", rt_order = 74, rt_name = "inter-group-1-2", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_74();
  (* rt_role = "connection", rt_spec = "connection_75", rt_order = 75, rt_name = "inter-group-1-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_75();
  (* rt_role = "connection", rt_spec = "connection_76", rt_order = 76, rt_name = "inter-group-1-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_76();
  (* rt_role = "connection", rt_spec = "connection_77", rt_order = 77, rt_name = "inter-group-1-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_77();
  (* rt_role = "connection", rt_spec = "connection_78", rt_order = 78, rt_name = "inter-group-1-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_78();
  (* rt_role = "connection", rt_spec = "connection_79", rt_order = 79, rt_name = "inter-group-1-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_79();
  (* rt_role = "connection", rt_spec = "connection_80", rt_order = 80, rt_name = "inter-group-1-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_80();
  (* rt_role = "connection", rt_spec = "connection_81", rt_order = 81, rt_name = "inter-group-1-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_81();
  (* rt_role = "connection", rt_spec = "connection_82", rt_order = 82, rt_name = "inter-group-1-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_82();
  (* rt_role = "connection", rt_spec = "connection_83", rt_order = 83, rt_name = "inter-group-1-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_83();
  (* rt_role = "connection", rt_spec = "connection_84", rt_order = 84, rt_name = "inter-group-1-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_84();
  (* rt_role = "connection", rt_spec = "connection_85", rt_order = 85, rt_name = "inter-group-1-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_85();
  (* rt_role = "connection", rt_spec = "connection_86", rt_order = 86, rt_name = "inter-group-1-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_86();
  (* rt_role = "connection", rt_spec = "connection_87", rt_order = 87, rt_name = "inter-group-1-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_87();
  (* rt_role = "connection", rt_spec = "connection_88", rt_order = 88, rt_name = "inter-group-1-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_88();
  (* rt_role = "connection", rt_spec = "connection_89", rt_order = 89, rt_name = "inter-group-1-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_89();
  (* rt_role = "connection", rt_spec = "connection_90", rt_order = 90, rt_name = "inter-group-1-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_90();
  (* rt_role = "connection", rt_spec = "connection_91", rt_order = 91, rt_name = "inter-group-1-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_91();
  (* rt_role = "connection", rt_spec = "connection_92", rt_order = 92, rt_name = "inter-group-1-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_92();
  (* rt_role = "connection", rt_spec = "connection_93", rt_order = 93, rt_name = "inter-group-1-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_93();
  (* rt_role = "connection", rt_spec = "connection_94", rt_order = 94, rt_name = "inter-group-1-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_94();
  (* rt_role = "connection", rt_spec = "connection_95", rt_order = 95, rt_name = "inter-group-1-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_95();
  (* rt_role = "connection", rt_spec = "connection_96", rt_order = 96, rt_name = "inter-group-1-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_96();
  (* rt_role = "connection", rt_spec = "connection_97", rt_order = 97, rt_name = "inter-group-1-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_97();
  (* rt_role = "connection", rt_spec = "connection_98", rt_order = 98, rt_name = "inter-group-1-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_98();
  (* rt_role = "connection", rt_spec = "connection_99", rt_order = 99, rt_name = "inter-group-1-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_99();
  (* rt_role = "connection", rt_spec = "connection_100", rt_order = 100, rt_name = "inter-group-1-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_100();
  (* rt_role = "connection", rt_spec = "connection_101", rt_order = 101, rt_name = "inter-group-1-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_101();
  (* rt_role = "connection", rt_spec = "connection_102", rt_order = 102, rt_name = "inter-group-1-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_102();
  (* rt_role = "connection", rt_spec = "connection_103", rt_order = 103, rt_name = "inter-group-1-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_103();
  (* rt_role = "connection", rt_spec = "connection_104", rt_order = 104, rt_name = "inter-group-1-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_104();
  (* rt_role = "connection", rt_spec = "connection_105", rt_order = 105, rt_name = "inter-group-1-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_105();
  (* rt_role = "connection", rt_spec = "connection_106", rt_order = 106, rt_name = "inter-group-1-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_106();
  (* rt_role = "connection", rt_spec = "connection_107", rt_order = 107, rt_name = "inter-group-1-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_107();
  (* rt_role = "connection", rt_spec = "connection_108", rt_order = 108, rt_name = "inter-group-1-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_108();
  (* rt_role = "connection", rt_spec = "connection_109", rt_order = 109, rt_name = "inter-group-1-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_109();
  (* rt_role = "connection", rt_spec = "connection_110", rt_order = 110, rt_name = "inter-group-1-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_110();
  (* rt_role = "connection", rt_spec = "connection_111", rt_order = 111, rt_name = "inter-group-1-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_111();
  (* rt_role = "connection", rt_spec = "connection_112", rt_order = 112, rt_name = "inter-group-1-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_112();
  (* rt_role = "connection", rt_spec = "connection_113", rt_order = 113, rt_name = "inter-group-1-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_113();
  (* rt_role = "connection", rt_spec = "connection_114", rt_order = 114, rt_name = "inter-group-1-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_114();
  (* rt_role = "connection", rt_spec = "connection_115", rt_order = 115, rt_name = "inter-group-1-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_115();
  (* rt_role = "connection", rt_spec = "connection_116", rt_order = 116, rt_name = "inter-group-1-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_116();
  (* rt_role = "connection", rt_spec = "connection_117", rt_order = 117, rt_name = "inter-group-1-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_117();
  (* rt_role = "connection", rt_spec = "connection_118", rt_order = 118, rt_name = "inter-group-1-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_118();
  (* rt_role = "connection", rt_spec = "connection_119", rt_order = 119, rt_name = "inter-group-1-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_119();
  (* rt_role = "connection", rt_spec = "connection_120", rt_order = 120, rt_name = "inter-group-1-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_120();
  (* rt_role = "connection", rt_spec = "connection_121", rt_order = 121, rt_name = "inter-group-1-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_121();
  (* rt_role = "connection", rt_spec = "connection_122", rt_order = 122, rt_name = "inter-group-1-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_122();
  (* rt_role = "connection", rt_spec = "connection_123", rt_order = 123, rt_name = "inter-group-1-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_123();
  (* rt_role = "connection", rt_spec = "connection_124", rt_order = 124, rt_name = "inter-group-1-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_124();
  (* rt_role = "connection", rt_spec = "connection_125", rt_order = 125, rt_name = "inter-group-1-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_125();
  (* rt_role = "connection", rt_spec = "connection_126", rt_order = 126, rt_name = "inter-group-1-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_126();
  (* rt_role = "connection", rt_spec = "connection_127", rt_order = 127, rt_name = "inter-group-1-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_127();
  (* rt_role = "connection", rt_spec = "connection_128", rt_order = 128, rt_name = "inter-group-1-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_128();
  (* rt_role = "connection", rt_spec = "connection_129", rt_order = 129, rt_name = "inter-group-1-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_129();
  (* rt_role = "connection", rt_spec = "connection_130", rt_order = 130, rt_name = "inter-group-1-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_130();
  (* rt_role = "connection", rt_spec = "connection_131", rt_order = 131, rt_name = "inter-group-1-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_131();
  (* rt_role = "connection", rt_spec = "connection_132", rt_order = 132, rt_name = "inter-group-1-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_132();
  (* rt_role = "connection", rt_spec = "connection_133", rt_order = 133, rt_name = "inter-group-1-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_133();
  (* rt_role = "connection", rt_spec = "connection_134", rt_order = 134, rt_name = "inter-group-1-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_134();
  (* rt_role = "connection", rt_spec = "connection_135", rt_order = 135, rt_name = "inter-group-1-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_135();
  (* rt_role = "connection", rt_spec = "connection_136", rt_order = 136, rt_name = "inter-group-1-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_136();
  (* rt_role = "connection", rt_spec = "connection_137", rt_order = 137, rt_name = "inter-group-1-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_137();
  (* rt_role = "connection", rt_spec = "connection_138", rt_order = 138, rt_name = "inter-group-1-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_138();
  (* rt_role = "connection", rt_spec = "connection_139", rt_order = 139, rt_name = "inter-group-1-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_139();
  (* rt_role = "connection", rt_spec = "connection_140", rt_order = 140, rt_name = "inter-group-1-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_140();
  (* rt_role = "connection", rt_spec = "connection_141", rt_order = 141, rt_name = "inter-group-1-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_141();
  (* rt_role = "connection", rt_spec = "connection_142", rt_order = 142, rt_name = "inter-group-1-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_142();
  (* rt_role = "connection", rt_spec = "connection_143", rt_order = 143, rt_name = "inter-group-1-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_143();
  (* rt_role = "connection", rt_spec = "connection_144", rt_order = 144, rt_name = "inter-group-1-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_144();
  (* rt_role = "connection", rt_spec = "connection_145", rt_order = 145, rt_name = "inter-group-1-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_145();
  (* rt_role = "connection", rt_spec = "connection_146", rt_order = 146, rt_name = "inter-group-2-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_146();
  (* rt_role = "connection", rt_spec = "connection_147", rt_order = 147, rt_name = "inter-group-2-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_147();
  (* rt_role = "connection", rt_spec = "connection_148", rt_order = 148, rt_name = "inter-group-2-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_148();
  (* rt_role = "connection", rt_spec = "connection_149", rt_order = 149, rt_name = "inter-group-2-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_149();
  (* rt_role = "connection", rt_spec = "connection_150", rt_order = 150, rt_name = "inter-group-2-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_150();
  (* rt_role = "connection", rt_spec = "connection_151", rt_order = 151, rt_name = "inter-group-2-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_151();
  (* rt_role = "connection", rt_spec = "connection_152", rt_order = 152, rt_name = "inter-group-2-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_152();
  (* rt_role = "connection", rt_spec = "connection_153", rt_order = 153, rt_name = "inter-group-2-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_153();
  (* rt_role = "connection", rt_spec = "connection_154", rt_order = 154, rt_name = "inter-group-2-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_154();
  (* rt_role = "connection", rt_spec = "connection_155", rt_order = 155, rt_name = "inter-group-2-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_155();
  (* rt_role = "connection", rt_spec = "connection_156", rt_order = 156, rt_name = "inter-group-2-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_156();
  (* rt_role = "connection", rt_spec = "connection_157", rt_order = 157, rt_name = "inter-group-2-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_157();
  (* rt_role = "connection", rt_spec = "connection_158", rt_order = 158, rt_name = "inter-group-2-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_158();
  (* rt_role = "connection", rt_spec = "connection_159", rt_order = 159, rt_name = "inter-group-2-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_159();
  (* rt_role = "connection", rt_spec = "connection_160", rt_order = 160, rt_name = "inter-group-2-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_160();
  (* rt_role = "connection", rt_spec = "connection_161", rt_order = 161, rt_name = "inter-group-2-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_161();
  (* rt_role = "connection", rt_spec = "connection_162", rt_order = 162, rt_name = "inter-group-2-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_162();
  (* rt_role = "connection", rt_spec = "connection_163", rt_order = 163, rt_name = "inter-group-2-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_163();
  (* rt_role = "connection", rt_spec = "connection_164", rt_order = 164, rt_name = "inter-group-2-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_164();
  (* rt_role = "connection", rt_spec = "connection_165", rt_order = 165, rt_name = "inter-group-2-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_165();
  (* rt_role = "connection", rt_spec = "connection_166", rt_order = 166, rt_name = "inter-group-2-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_166();
  (* rt_role = "connection", rt_spec = "connection_167", rt_order = 167, rt_name = "inter-group-2-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_167();
  (* rt_role = "connection", rt_spec = "connection_168", rt_order = 168, rt_name = "inter-group-2-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_168();
  (* rt_role = "connection", rt_spec = "connection_169", rt_order = 169, rt_name = "inter-group-2-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_169();
  (* rt_role = "connection", rt_spec = "connection_170", rt_order = 170, rt_name = "inter-group-2-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_170();
  (* rt_role = "connection", rt_spec = "connection_171", rt_order = 171, rt_name = "inter-group-2-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_171();
  (* rt_role = "connection", rt_spec = "connection_172", rt_order = 172, rt_name = "inter-group-2-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_172();
  (* rt_role = "connection", rt_spec = "connection_173", rt_order = 173, rt_name = "inter-group-2-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_173();
  (* rt_role = "connection", rt_spec = "connection_174", rt_order = 174, rt_name = "inter-group-2-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_174();
  (* rt_role = "connection", rt_spec = "connection_175", rt_order = 175, rt_name = "inter-group-2-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_175();
  (* rt_role = "connection", rt_spec = "connection_176", rt_order = 176, rt_name = "inter-group-2-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_176();
  (* rt_role = "connection", rt_spec = "connection_177", rt_order = 177, rt_name = "inter-group-2-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_177();
  (* rt_role = "connection", rt_spec = "connection_178", rt_order = 178, rt_name = "inter-group-2-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_178();
  (* rt_role = "connection", rt_spec = "connection_179", rt_order = 179, rt_name = "inter-group-2-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_179();
  (* rt_role = "connection", rt_spec = "connection_180", rt_order = 180, rt_name = "inter-group-2-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_180();
  (* rt_role = "connection", rt_spec = "connection_181", rt_order = 181, rt_name = "inter-group-2-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_181();
  (* rt_role = "connection", rt_spec = "connection_182", rt_order = 182, rt_name = "inter-group-2-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_182();
  (* rt_role = "connection", rt_spec = "connection_183", rt_order = 183, rt_name = "inter-group-2-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_183();
  (* rt_role = "connection", rt_spec = "connection_184", rt_order = 184, rt_name = "inter-group-2-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_184();
  (* rt_role = "connection", rt_spec = "connection_185", rt_order = 185, rt_name = "inter-group-2-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_185();
  (* rt_role = "connection", rt_spec = "connection_186", rt_order = 186, rt_name = "inter-group-2-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_186();
  (* rt_role = "connection", rt_spec = "connection_187", rt_order = 187, rt_name = "inter-group-2-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_187();
  (* rt_role = "connection", rt_spec = "connection_188", rt_order = 188, rt_name = "inter-group-2-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_188();
  (* rt_role = "connection", rt_spec = "connection_189", rt_order = 189, rt_name = "inter-group-2-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_189();
  (* rt_role = "connection", rt_spec = "connection_190", rt_order = 190, rt_name = "inter-group-2-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_190();
  (* rt_role = "connection", rt_spec = "connection_191", rt_order = 191, rt_name = "inter-group-2-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_191();
  (* rt_role = "connection", rt_spec = "connection_192", rt_order = 192, rt_name = "inter-group-2-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_192();
  (* rt_role = "connection", rt_spec = "connection_193", rt_order = 193, rt_name = "inter-group-2-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_193();
  (* rt_role = "connection", rt_spec = "connection_194", rt_order = 194, rt_name = "inter-group-2-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_194();
  (* rt_role = "connection", rt_spec = "connection_195", rt_order = 195, rt_name = "inter-group-2-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_195();
  (* rt_role = "connection", rt_spec = "connection_196", rt_order = 196, rt_name = "inter-group-2-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_196();
  (* rt_role = "connection", rt_spec = "connection_197", rt_order = 197, rt_name = "inter-group-2-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_197();
  (* rt_role = "connection", rt_spec = "connection_198", rt_order = 198, rt_name = "inter-group-2-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_198();
  (* rt_role = "connection", rt_spec = "connection_199", rt_order = 199, rt_name = "inter-group-2-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_199();
  (* rt_role = "connection", rt_spec = "connection_200", rt_order = 200, rt_name = "inter-group-2-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_200();
  (* rt_role = "connection", rt_spec = "connection_201", rt_order = 201, rt_name = "inter-group-2-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_201();
  (* rt_role = "connection", rt_spec = "connection_202", rt_order = 202, rt_name = "inter-group-2-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_202();
  (* rt_role = "connection", rt_spec = "connection_203", rt_order = 203, rt_name = "inter-group-2-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_203();
  (* rt_role = "connection", rt_spec = "connection_204", rt_order = 204, rt_name = "inter-group-2-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_204();
  (* rt_role = "connection", rt_spec = "connection_205", rt_order = 205, rt_name = "inter-group-2-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_205();
  (* rt_role = "connection", rt_spec = "connection_206", rt_order = 206, rt_name = "inter-group-2-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_206();
  (* rt_role = "connection", rt_spec = "connection_207", rt_order = 207, rt_name = "inter-group-2-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_207();
  (* rt_role = "connection", rt_spec = "connection_208", rt_order = 208, rt_name = "inter-group-2-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_208();
  (* rt_role = "connection", rt_spec = "connection_209", rt_order = 209, rt_name = "inter-group-2-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_209();
  (* rt_role = "connection", rt_spec = "connection_210", rt_order = 210, rt_name = "inter-group-2-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_210();
  (* rt_role = "connection", rt_spec = "connection_211", rt_order = 211, rt_name = "inter-group-2-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_211();
  (* rt_role = "connection", rt_spec = "connection_212", rt_order = 212, rt_name = "inter-group-2-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_212();
  (* rt_role = "connection", rt_spec = "connection_213", rt_order = 213, rt_name = "inter-group-2-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_213();
  (* rt_role = "connection", rt_spec = "connection_214", rt_order = 214, rt_name = "inter-group-2-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_214();
  (* rt_role = "connection", rt_spec = "connection_215", rt_order = 215, rt_name = "inter-group-2-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_215();
  (* rt_role = "connection", rt_spec = "connection_216", rt_order = 216, rt_name = "inter-group-2-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_216();
  (* rt_role = "connection", rt_spec = "connection_217", rt_order = 217, rt_name = "inter-group-3-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_217();
  (* rt_role = "connection", rt_spec = "connection_218", rt_order = 218, rt_name = "inter-group-3-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_218();
  (* rt_role = "connection", rt_spec = "connection_219", rt_order = 219, rt_name = "inter-group-3-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_219();
  (* rt_role = "connection", rt_spec = "connection_220", rt_order = 220, rt_name = "inter-group-3-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_220();
  (* rt_role = "connection", rt_spec = "connection_221", rt_order = 221, rt_name = "inter-group-3-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_221();
  (* rt_role = "connection", rt_spec = "connection_222", rt_order = 222, rt_name = "inter-group-3-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_222();
  (* rt_role = "connection", rt_spec = "connection_223", rt_order = 223, rt_name = "inter-group-3-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_223();
  (* rt_role = "connection", rt_spec = "connection_224", rt_order = 224, rt_name = "inter-group-3-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_224();
  (* rt_role = "connection", rt_spec = "connection_225", rt_order = 225, rt_name = "inter-group-3-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_225();
  (* rt_role = "connection", rt_spec = "connection_226", rt_order = 226, rt_name = "inter-group-3-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_226();
  (* rt_role = "connection", rt_spec = "connection_227", rt_order = 227, rt_name = "inter-group-3-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_227();
  (* rt_role = "connection", rt_spec = "connection_228", rt_order = 228, rt_name = "inter-group-3-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_228();
  (* rt_role = "connection", rt_spec = "connection_229", rt_order = 229, rt_name = "inter-group-3-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_229();
  (* rt_role = "connection", rt_spec = "connection_230", rt_order = 230, rt_name = "inter-group-3-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_230();
  (* rt_role = "connection", rt_spec = "connection_231", rt_order = 231, rt_name = "inter-group-3-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_231();
  (* rt_role = "connection", rt_spec = "connection_232", rt_order = 232, rt_name = "inter-group-3-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_232();
  (* rt_role = "connection", rt_spec = "connection_233", rt_order = 233, rt_name = "inter-group-3-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_233();
  (* rt_role = "connection", rt_spec = "connection_234", rt_order = 234, rt_name = "inter-group-3-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_234();
  (* rt_role = "connection", rt_spec = "connection_235", rt_order = 235, rt_name = "inter-group-3-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_235();
  (* rt_role = "connection", rt_spec = "connection_236", rt_order = 236, rt_name = "inter-group-3-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_236();
  (* rt_role = "connection", rt_spec = "connection_237", rt_order = 237, rt_name = "inter-group-3-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_237();
  (* rt_role = "connection", rt_spec = "connection_238", rt_order = 238, rt_name = "inter-group-3-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_238();
  (* rt_role = "connection", rt_spec = "connection_239", rt_order = 239, rt_name = "inter-group-3-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_239();
  (* rt_role = "connection", rt_spec = "connection_240", rt_order = 240, rt_name = "inter-group-3-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_240();
  (* rt_role = "connection", rt_spec = "connection_241", rt_order = 241, rt_name = "inter-group-3-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_241();
  (* rt_role = "connection", rt_spec = "connection_242", rt_order = 242, rt_name = "inter-group-3-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_242();
  (* rt_role = "connection", rt_spec = "connection_243", rt_order = 243, rt_name = "inter-group-3-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_243();
  (* rt_role = "connection", rt_spec = "connection_244", rt_order = 244, rt_name = "inter-group-3-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_244();
  (* rt_role = "connection", rt_spec = "connection_245", rt_order = 245, rt_name = "inter-group-3-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_245();
  (* rt_role = "connection", rt_spec = "connection_246", rt_order = 246, rt_name = "inter-group-3-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_246();
  (* rt_role = "connection", rt_spec = "connection_247", rt_order = 247, rt_name = "inter-group-3-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_247();
  (* rt_role = "connection", rt_spec = "connection_248", rt_order = 248, rt_name = "inter-group-3-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_248();
  (* rt_role = "connection", rt_spec = "connection_249", rt_order = 249, rt_name = "inter-group-3-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_249();
  (* rt_role = "connection", rt_spec = "connection_250", rt_order = 250, rt_name = "inter-group-3-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_250();
  (* rt_role = "connection", rt_spec = "connection_251", rt_order = 251, rt_name = "inter-group-3-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_251();
  (* rt_role = "connection", rt_spec = "connection_252", rt_order = 252, rt_name = "inter-group-3-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_252();
  (* rt_role = "connection", rt_spec = "connection_253", rt_order = 253, rt_name = "inter-group-3-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_253();
  (* rt_role = "connection", rt_spec = "connection_254", rt_order = 254, rt_name = "inter-group-3-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_254();
  (* rt_role = "connection", rt_spec = "connection_255", rt_order = 255, rt_name = "inter-group-3-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_255();
  (* rt_role = "connection", rt_spec = "connection_256", rt_order = 256, rt_name = "inter-group-3-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_256();
  (* rt_role = "connection", rt_spec = "connection_257", rt_order = 257, rt_name = "inter-group-3-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_257();
  (* rt_role = "connection", rt_spec = "connection_258", rt_order = 258, rt_name = "inter-group-3-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_258();
  (* rt_role = "connection", rt_spec = "connection_259", rt_order = 259, rt_name = "inter-group-3-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_259();
  (* rt_role = "connection", rt_spec = "connection_260", rt_order = 260, rt_name = "inter-group-3-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_260();
  (* rt_role = "connection", rt_spec = "connection_261", rt_order = 261, rt_name = "inter-group-3-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_261();
  (* rt_role = "connection", rt_spec = "connection_262", rt_order = 262, rt_name = "inter-group-3-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_262();
  (* rt_role = "connection", rt_spec = "connection_263", rt_order = 263, rt_name = "inter-group-3-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_263();
  (* rt_role = "connection", rt_spec = "connection_264", rt_order = 264, rt_name = "inter-group-3-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_264();
  (* rt_role = "connection", rt_spec = "connection_265", rt_order = 265, rt_name = "inter-group-3-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_265();
  (* rt_role = "connection", rt_spec = "connection_266", rt_order = 266, rt_name = "inter-group-3-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_266();
  (* rt_role = "connection", rt_spec = "connection_267", rt_order = 267, rt_name = "inter-group-3-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_267();
  (* rt_role = "connection", rt_spec = "connection_268", rt_order = 268, rt_name = "inter-group-3-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_268();
  (* rt_role = "connection", rt_spec = "connection_269", rt_order = 269, rt_name = "inter-group-3-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_269();
  (* rt_role = "connection", rt_spec = "connection_270", rt_order = 270, rt_name = "inter-group-3-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_270();
  (* rt_role = "connection", rt_spec = "connection_271", rt_order = 271, rt_name = "inter-group-3-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_271();
  (* rt_role = "connection", rt_spec = "connection_272", rt_order = 272, rt_name = "inter-group-3-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_272();
  (* rt_role = "connection", rt_spec = "connection_273", rt_order = 273, rt_name = "inter-group-3-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_273();
  (* rt_role = "connection", rt_spec = "connection_274", rt_order = 274, rt_name = "inter-group-3-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_274();
  (* rt_role = "connection", rt_spec = "connection_275", rt_order = 275, rt_name = "inter-group-3-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_275();
  (* rt_role = "connection", rt_spec = "connection_276", rt_order = 276, rt_name = "inter-group-3-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_276();
  (* rt_role = "connection", rt_spec = "connection_277", rt_order = 277, rt_name = "inter-group-3-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_277();
  (* rt_role = "connection", rt_spec = "connection_278", rt_order = 278, rt_name = "inter-group-3-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_278();
  (* rt_role = "connection", rt_spec = "connection_279", rt_order = 279, rt_name = "inter-group-3-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_279();
  (* rt_role = "connection", rt_spec = "connection_280", rt_order = 280, rt_name = "inter-group-3-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_280();
  (* rt_role = "connection", rt_spec = "connection_281", rt_order = 281, rt_name = "inter-group-3-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_281();
  (* rt_role = "connection", rt_spec = "connection_282", rt_order = 282, rt_name = "inter-group-3-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_282();
  (* rt_role = "connection", rt_spec = "connection_283", rt_order = 283, rt_name = "inter-group-3-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_283();
  (* rt_role = "connection", rt_spec = "connection_284", rt_order = 284, rt_name = "inter-group-3-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_284();
  (* rt_role = "connection", rt_spec = "connection_285", rt_order = 285, rt_name = "inter-group-3-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_285();
  (* rt_role = "connection", rt_spec = "connection_286", rt_order = 286, rt_name = "inter-group-3-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_286();
  (* rt_role = "connection", rt_spec = "connection_287", rt_order = 287, rt_name = "inter-group-4-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_287();
  (* rt_role = "connection", rt_spec = "connection_288", rt_order = 288, rt_name = "inter-group-4-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_288();
  (* rt_role = "connection", rt_spec = "connection_289", rt_order = 289, rt_name = "inter-group-4-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_289();
  (* rt_role = "connection", rt_spec = "connection_290", rt_order = 290, rt_name = "inter-group-4-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_290();
  (* rt_role = "connection", rt_spec = "connection_291", rt_order = 291, rt_name = "inter-group-4-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_291();
  (* rt_role = "connection", rt_spec = "connection_292", rt_order = 292, rt_name = "inter-group-4-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_292();
  (* rt_role = "connection", rt_spec = "connection_293", rt_order = 293, rt_name = "inter-group-4-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_293();
  (* rt_role = "connection", rt_spec = "connection_294", rt_order = 294, rt_name = "inter-group-4-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_294();
  (* rt_role = "connection", rt_spec = "connection_295", rt_order = 295, rt_name = "inter-group-4-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_295();
  (* rt_role = "connection", rt_spec = "connection_296", rt_order = 296, rt_name = "inter-group-4-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_296();
  (* rt_role = "connection", rt_spec = "connection_297", rt_order = 297, rt_name = "inter-group-4-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_297();
  (* rt_role = "connection", rt_spec = "connection_298", rt_order = 298, rt_name = "inter-group-4-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_298();
  (* rt_role = "connection", rt_spec = "connection_299", rt_order = 299, rt_name = "inter-group-4-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_299();
  (* rt_role = "connection", rt_spec = "connection_300", rt_order = 300, rt_name = "inter-group-4-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_300();
  (* rt_role = "connection", rt_spec = "connection_301", rt_order = 301, rt_name = "inter-group-4-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_301();
  (* rt_role = "connection", rt_spec = "connection_302", rt_order = 302, rt_name = "inter-group-4-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_302();
  (* rt_role = "connection", rt_spec = "connection_303", rt_order = 303, rt_name = "inter-group-4-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_303();
  (* rt_role = "connection", rt_spec = "connection_304", rt_order = 304, rt_name = "inter-group-4-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_304();
  (* rt_role = "connection", rt_spec = "connection_305", rt_order = 305, rt_name = "inter-group-4-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_305();
  (* rt_role = "connection", rt_spec = "connection_306", rt_order = 306, rt_name = "inter-group-4-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_306();
  (* rt_role = "connection", rt_spec = "connection_307", rt_order = 307, rt_name = "inter-group-4-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_307();
  (* rt_role = "connection", rt_spec = "connection_308", rt_order = 308, rt_name = "inter-group-4-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_308();
  (* rt_role = "connection", rt_spec = "connection_309", rt_order = 309, rt_name = "inter-group-4-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_309();
  (* rt_role = "connection", rt_spec = "connection_310", rt_order = 310, rt_name = "inter-group-4-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_310();
  (* rt_role = "connection", rt_spec = "connection_311", rt_order = 311, rt_name = "inter-group-4-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_311();
  (* rt_role = "connection", rt_spec = "connection_312", rt_order = 312, rt_name = "inter-group-4-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_312();
  (* rt_role = "connection", rt_spec = "connection_313", rt_order = 313, rt_name = "inter-group-4-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_313();
  (* rt_role = "connection", rt_spec = "connection_314", rt_order = 314, rt_name = "inter-group-4-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_314();
  (* rt_role = "connection", rt_spec = "connection_315", rt_order = 315, rt_name = "inter-group-4-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_315();
  (* rt_role = "connection", rt_spec = "connection_316", rt_order = 316, rt_name = "inter-group-4-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_316();
  (* rt_role = "connection", rt_spec = "connection_317", rt_order = 317, rt_name = "inter-group-4-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_317();
  (* rt_role = "connection", rt_spec = "connection_318", rt_order = 318, rt_name = "inter-group-4-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_318();
  (* rt_role = "connection", rt_spec = "connection_319", rt_order = 319, rt_name = "inter-group-4-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_319();
  (* rt_role = "connection", rt_spec = "connection_320", rt_order = 320, rt_name = "inter-group-4-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_320();
  (* rt_role = "connection", rt_spec = "connection_321", rt_order = 321, rt_name = "inter-group-4-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_321();
  (* rt_role = "connection", rt_spec = "connection_322", rt_order = 322, rt_name = "inter-group-4-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_322();
  (* rt_role = "connection", rt_spec = "connection_323", rt_order = 323, rt_name = "inter-group-4-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_323();
  (* rt_role = "connection", rt_spec = "connection_324", rt_order = 324, rt_name = "inter-group-4-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_324();
  (* rt_role = "connection", rt_spec = "connection_325", rt_order = 325, rt_name = "inter-group-4-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_325();
  (* rt_role = "connection", rt_spec = "connection_326", rt_order = 326, rt_name = "inter-group-4-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_326();
  (* rt_role = "connection", rt_spec = "connection_327", rt_order = 327, rt_name = "inter-group-4-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_327();
  (* rt_role = "connection", rt_spec = "connection_328", rt_order = 328, rt_name = "inter-group-4-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_328();
  (* rt_role = "connection", rt_spec = "connection_329", rt_order = 329, rt_name = "inter-group-4-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_329();
  (* rt_role = "connection", rt_spec = "connection_330", rt_order = 330, rt_name = "inter-group-4-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_330();
  (* rt_role = "connection", rt_spec = "connection_331", rt_order = 331, rt_name = "inter-group-4-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_331();
  (* rt_role = "connection", rt_spec = "connection_332", rt_order = 332, rt_name = "inter-group-4-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_332();
  (* rt_role = "connection", rt_spec = "connection_333", rt_order = 333, rt_name = "inter-group-4-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_333();
  (* rt_role = "connection", rt_spec = "connection_334", rt_order = 334, rt_name = "inter-group-4-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_334();
  (* rt_role = "connection", rt_spec = "connection_335", rt_order = 335, rt_name = "inter-group-4-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_335();
  (* rt_role = "connection", rt_spec = "connection_336", rt_order = 336, rt_name = "inter-group-4-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_336();
  (* rt_role = "connection", rt_spec = "connection_337", rt_order = 337, rt_name = "inter-group-4-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_337();
  (* rt_role = "connection", rt_spec = "connection_338", rt_order = 338, rt_name = "inter-group-4-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_338();
  (* rt_role = "connection", rt_spec = "connection_339", rt_order = 339, rt_name = "inter-group-4-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_339();
  (* rt_role = "connection", rt_spec = "connection_340", rt_order = 340, rt_name = "inter-group-4-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_340();
  (* rt_role = "connection", rt_spec = "connection_341", rt_order = 341, rt_name = "inter-group-4-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_341();
  (* rt_role = "connection", rt_spec = "connection_342", rt_order = 342, rt_name = "inter-group-4-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_342();
  (* rt_role = "connection", rt_spec = "connection_343", rt_order = 343, rt_name = "inter-group-4-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_343();
  (* rt_role = "connection", rt_spec = "connection_344", rt_order = 344, rt_name = "inter-group-4-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_344();
  (* rt_role = "connection", rt_spec = "connection_345", rt_order = 345, rt_name = "inter-group-4-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_345();
  (* rt_role = "connection", rt_spec = "connection_346", rt_order = 346, rt_name = "inter-group-4-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_346();
  (* rt_role = "connection", rt_spec = "connection_347", rt_order = 347, rt_name = "inter-group-4-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_347();
  (* rt_role = "connection", rt_spec = "connection_348", rt_order = 348, rt_name = "inter-group-4-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_348();
  (* rt_role = "connection", rt_spec = "connection_349", rt_order = 349, rt_name = "inter-group-4-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_349();
  (* rt_role = "connection", rt_spec = "connection_350", rt_order = 350, rt_name = "inter-group-4-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_350();
  (* rt_role = "connection", rt_spec = "connection_351", rt_order = 351, rt_name = "inter-group-4-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_351();
  (* rt_role = "connection", rt_spec = "connection_352", rt_order = 352, rt_name = "inter-group-4-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_352();
  (* rt_role = "connection", rt_spec = "connection_353", rt_order = 353, rt_name = "inter-group-4-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_353();
  (* rt_role = "connection", rt_spec = "connection_354", rt_order = 354, rt_name = "inter-group-4-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_354();
  (* rt_role = "connection", rt_spec = "connection_355", rt_order = 355, rt_name = "inter-group-4-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_355();
  (* rt_role = "connection", rt_spec = "connection_356", rt_order = 356, rt_name = "inter-group-5-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_356();
  (* rt_role = "connection", rt_spec = "connection_357", rt_order = 357, rt_name = "inter-group-5-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_357();
  (* rt_role = "connection", rt_spec = "connection_358", rt_order = 358, rt_name = "inter-group-5-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_358();
  (* rt_role = "connection", rt_spec = "connection_359", rt_order = 359, rt_name = "inter-group-5-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_359();
  (* rt_role = "connection", rt_spec = "connection_360", rt_order = 360, rt_name = "inter-group-5-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_360();
  (* rt_role = "connection", rt_spec = "connection_361", rt_order = 361, rt_name = "inter-group-5-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_361();
  (* rt_role = "connection", rt_spec = "connection_362", rt_order = 362, rt_name = "inter-group-5-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_362();
  (* rt_role = "connection", rt_spec = "connection_363", rt_order = 363, rt_name = "inter-group-5-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_363();
  (* rt_role = "connection", rt_spec = "connection_364", rt_order = 364, rt_name = "inter-group-5-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_364();
  (* rt_role = "connection", rt_spec = "connection_365", rt_order = 365, rt_name = "inter-group-5-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_365();
  (* rt_role = "connection", rt_spec = "connection_366", rt_order = 366, rt_name = "inter-group-5-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_366();
  (* rt_role = "connection", rt_spec = "connection_367", rt_order = 367, rt_name = "inter-group-5-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_367();
  (* rt_role = "connection", rt_spec = "connection_368", rt_order = 368, rt_name = "inter-group-5-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_368();
  (* rt_role = "connection", rt_spec = "connection_369", rt_order = 369, rt_name = "inter-group-5-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_369();
  (* rt_role = "connection", rt_spec = "connection_370", rt_order = 370, rt_name = "inter-group-5-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_370();
  (* rt_role = "connection", rt_spec = "connection_371", rt_order = 371, rt_name = "inter-group-5-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_371();
  (* rt_role = "connection", rt_spec = "connection_372", rt_order = 372, rt_name = "inter-group-5-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_372();
  (* rt_role = "connection", rt_spec = "connection_373", rt_order = 373, rt_name = "inter-group-5-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_373();
  (* rt_role = "connection", rt_spec = "connection_374", rt_order = 374, rt_name = "inter-group-5-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_374();
  (* rt_role = "connection", rt_spec = "connection_375", rt_order = 375, rt_name = "inter-group-5-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_375();
  (* rt_role = "connection", rt_spec = "connection_376", rt_order = 376, rt_name = "inter-group-5-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_376();
  (* rt_role = "connection", rt_spec = "connection_377", rt_order = 377, rt_name = "inter-group-5-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_377();
  (* rt_role = "connection", rt_spec = "connection_378", rt_order = 378, rt_name = "inter-group-5-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_378();
  (* rt_role = "connection", rt_spec = "connection_379", rt_order = 379, rt_name = "inter-group-5-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_379();
  (* rt_role = "connection", rt_spec = "connection_380", rt_order = 380, rt_name = "inter-group-5-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_380();
  (* rt_role = "connection", rt_spec = "connection_381", rt_order = 381, rt_name = "inter-group-5-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_381();
  (* rt_role = "connection", rt_spec = "connection_382", rt_order = 382, rt_name = "inter-group-5-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_382();
  (* rt_role = "connection", rt_spec = "connection_383", rt_order = 383, rt_name = "inter-group-5-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_383();
  (* rt_role = "connection", rt_spec = "connection_384", rt_order = 384, rt_name = "inter-group-5-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_384();
  (* rt_role = "connection", rt_spec = "connection_385", rt_order = 385, rt_name = "inter-group-5-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_385();
  (* rt_role = "connection", rt_spec = "connection_386", rt_order = 386, rt_name = "inter-group-5-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_386();
  (* rt_role = "connection", rt_spec = "connection_387", rt_order = 387, rt_name = "inter-group-5-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_387();
  (* rt_role = "connection", rt_spec = "connection_388", rt_order = 388, rt_name = "inter-group-5-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_388();
  (* rt_role = "connection", rt_spec = "connection_389", rt_order = 389, rt_name = "inter-group-5-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_389();
  (* rt_role = "connection", rt_spec = "connection_390", rt_order = 390, rt_name = "inter-group-5-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_390();
  (* rt_role = "connection", rt_spec = "connection_391", rt_order = 391, rt_name = "inter-group-5-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_391();
  (* rt_role = "connection", rt_spec = "connection_392", rt_order = 392, rt_name = "inter-group-5-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_392();
  (* rt_role = "connection", rt_spec = "connection_393", rt_order = 393, rt_name = "inter-group-5-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_393();
  (* rt_role = "connection", rt_spec = "connection_394", rt_order = 394, rt_name = "inter-group-5-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_394();
  (* rt_role = "connection", rt_spec = "connection_395", rt_order = 395, rt_name = "inter-group-5-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_395();
  (* rt_role = "connection", rt_spec = "connection_396", rt_order = 396, rt_name = "inter-group-5-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_396();
  (* rt_role = "connection", rt_spec = "connection_397", rt_order = 397, rt_name = "inter-group-5-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_397();
  (* rt_role = "connection", rt_spec = "connection_398", rt_order = 398, rt_name = "inter-group-5-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_398();
  (* rt_role = "connection", rt_spec = "connection_399", rt_order = 399, rt_name = "inter-group-5-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_399();
  (* rt_role = "connection", rt_spec = "connection_400", rt_order = 400, rt_name = "inter-group-5-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_400();
  (* rt_role = "connection", rt_spec = "connection_401", rt_order = 401, rt_name = "inter-group-5-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_401();
  (* rt_role = "connection", rt_spec = "connection_402", rt_order = 402, rt_name = "inter-group-5-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_402();
  (* rt_role = "connection", rt_spec = "connection_403", rt_order = 403, rt_name = "inter-group-5-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_403();
  (* rt_role = "connection", rt_spec = "connection_404", rt_order = 404, rt_name = "inter-group-5-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_404();
  (* rt_role = "connection", rt_spec = "connection_405", rt_order = 405, rt_name = "inter-group-5-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_405();
  (* rt_role = "connection", rt_spec = "connection_406", rt_order = 406, rt_name = "inter-group-5-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_406();
  (* rt_role = "connection", rt_spec = "connection_407", rt_order = 407, rt_name = "inter-group-5-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_407();
  (* rt_role = "connection", rt_spec = "connection_408", rt_order = 408, rt_name = "inter-group-5-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_408();
  (* rt_role = "connection", rt_spec = "connection_409", rt_order = 409, rt_name = "inter-group-5-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_409();
  (* rt_role = "connection", rt_spec = "connection_410", rt_order = 410, rt_name = "inter-group-5-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_410();
  (* rt_role = "connection", rt_spec = "connection_411", rt_order = 411, rt_name = "inter-group-5-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_411();
  (* rt_role = "connection", rt_spec = "connection_412", rt_order = 412, rt_name = "inter-group-5-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_412();
  (* rt_role = "connection", rt_spec = "connection_413", rt_order = 413, rt_name = "inter-group-5-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_413();
  (* rt_role = "connection", rt_spec = "connection_414", rt_order = 414, rt_name = "inter-group-5-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_414();
  (* rt_role = "connection", rt_spec = "connection_415", rt_order = 415, rt_name = "inter-group-5-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_415();
  (* rt_role = "connection", rt_spec = "connection_416", rt_order = 416, rt_name = "inter-group-5-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_416();
  (* rt_role = "connection", rt_spec = "connection_417", rt_order = 417, rt_name = "inter-group-5-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_417();
  (* rt_role = "connection", rt_spec = "connection_418", rt_order = 418, rt_name = "inter-group-5-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_418();
  (* rt_role = "connection", rt_spec = "connection_419", rt_order = 419, rt_name = "inter-group-5-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_419();
  (* rt_role = "connection", rt_spec = "connection_420", rt_order = 420, rt_name = "inter-group-5-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_420();
  (* rt_role = "connection", rt_spec = "connection_421", rt_order = 421, rt_name = "inter-group-5-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_421();
  (* rt_role = "connection", rt_spec = "connection_422", rt_order = 422, rt_name = "inter-group-5-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_422();
  (* rt_role = "connection", rt_spec = "connection_423", rt_order = 423, rt_name = "inter-group-5-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_423();
  (* rt_role = "connection", rt_spec = "connection_424", rt_order = 424, rt_name = "inter-group-6-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_424();
  (* rt_role = "connection", rt_spec = "connection_425", rt_order = 425, rt_name = "inter-group-6-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_425();
  (* rt_role = "connection", rt_spec = "connection_426", rt_order = 426, rt_name = "inter-group-6-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_426();
  (* rt_role = "connection", rt_spec = "connection_427", rt_order = 427, rt_name = "inter-group-6-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_427();
  (* rt_role = "connection", rt_spec = "connection_428", rt_order = 428, rt_name = "inter-group-6-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_428();
  (* rt_role = "connection", rt_spec = "connection_429", rt_order = 429, rt_name = "inter-group-6-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_429();
  (* rt_role = "connection", rt_spec = "connection_430", rt_order = 430, rt_name = "inter-group-6-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_430();
  (* rt_role = "connection", rt_spec = "connection_431", rt_order = 431, rt_name = "inter-group-6-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_431();
  (* rt_role = "connection", rt_spec = "connection_432", rt_order = 432, rt_name = "inter-group-6-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_432();
  (* rt_role = "connection", rt_spec = "connection_433", rt_order = 433, rt_name = "inter-group-6-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_433();
  (* rt_role = "connection", rt_spec = "connection_434", rt_order = 434, rt_name = "inter-group-6-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_434();
  (* rt_role = "connection", rt_spec = "connection_435", rt_order = 435, rt_name = "inter-group-6-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_435();
  (* rt_role = "connection", rt_spec = "connection_436", rt_order = 436, rt_name = "inter-group-6-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_436();
  (* rt_role = "connection", rt_spec = "connection_437", rt_order = 437, rt_name = "inter-group-6-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_437();
  (* rt_role = "connection", rt_spec = "connection_438", rt_order = 438, rt_name = "inter-group-6-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_438();
  (* rt_role = "connection", rt_spec = "connection_439", rt_order = 439, rt_name = "inter-group-6-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_439();
  (* rt_role = "connection", rt_spec = "connection_440", rt_order = 440, rt_name = "inter-group-6-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_440();
  (* rt_role = "connection", rt_spec = "connection_441", rt_order = 441, rt_name = "inter-group-6-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_441();
  (* rt_role = "connection", rt_spec = "connection_442", rt_order = 442, rt_name = "inter-group-6-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_442();
  (* rt_role = "connection", rt_spec = "connection_443", rt_order = 443, rt_name = "inter-group-6-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_443();
  (* rt_role = "connection", rt_spec = "connection_444", rt_order = 444, rt_name = "inter-group-6-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_444();
  (* rt_role = "connection", rt_spec = "connection_445", rt_order = 445, rt_name = "inter-group-6-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_445();
  (* rt_role = "connection", rt_spec = "connection_446", rt_order = 446, rt_name = "inter-group-6-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_446();
  (* rt_role = "connection", rt_spec = "connection_447", rt_order = 447, rt_name = "inter-group-6-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_447();
  (* rt_role = "connection", rt_spec = "connection_448", rt_order = 448, rt_name = "inter-group-6-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_448();
  (* rt_role = "connection", rt_spec = "connection_449", rt_order = 449, rt_name = "inter-group-6-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_449();
  (* rt_role = "connection", rt_spec = "connection_450", rt_order = 450, rt_name = "inter-group-6-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_450();
  (* rt_role = "connection", rt_spec = "connection_451", rt_order = 451, rt_name = "inter-group-6-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_451();
  (* rt_role = "connection", rt_spec = "connection_452", rt_order = 452, rt_name = "inter-group-6-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_452();
  (* rt_role = "connection", rt_spec = "connection_453", rt_order = 453, rt_name = "inter-group-6-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_453();
  (* rt_role = "connection", rt_spec = "connection_454", rt_order = 454, rt_name = "inter-group-6-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_454();
  (* rt_role = "connection", rt_spec = "connection_455", rt_order = 455, rt_name = "inter-group-6-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_455();
  (* rt_role = "connection", rt_spec = "connection_456", rt_order = 456, rt_name = "inter-group-6-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_456();
  (* rt_role = "connection", rt_spec = "connection_457", rt_order = 457, rt_name = "inter-group-6-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_457();
  (* rt_role = "connection", rt_spec = "connection_458", rt_order = 458, rt_name = "inter-group-6-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_458();
  (* rt_role = "connection", rt_spec = "connection_459", rt_order = 459, rt_name = "inter-group-6-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_459();
  (* rt_role = "connection", rt_spec = "connection_460", rt_order = 460, rt_name = "inter-group-6-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_460();
  (* rt_role = "connection", rt_spec = "connection_461", rt_order = 461, rt_name = "inter-group-6-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_461();
  (* rt_role = "connection", rt_spec = "connection_462", rt_order = 462, rt_name = "inter-group-6-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_462();
  (* rt_role = "connection", rt_spec = "connection_463", rt_order = 463, rt_name = "inter-group-6-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_463();
  (* rt_role = "connection", rt_spec = "connection_464", rt_order = 464, rt_name = "inter-group-6-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_464();
  (* rt_role = "connection", rt_spec = "connection_465", rt_order = 465, rt_name = "inter-group-6-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_465();
  (* rt_role = "connection", rt_spec = "connection_466", rt_order = 466, rt_name = "inter-group-6-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_466();
  (* rt_role = "connection", rt_spec = "connection_467", rt_order = 467, rt_name = "inter-group-6-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_467();
  (* rt_role = "connection", rt_spec = "connection_468", rt_order = 468, rt_name = "inter-group-6-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_468();
  (* rt_role = "connection", rt_spec = "connection_469", rt_order = 469, rt_name = "inter-group-6-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_469();
  (* rt_role = "connection", rt_spec = "connection_470", rt_order = 470, rt_name = "inter-group-6-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_470();
  (* rt_role = "connection", rt_spec = "connection_471", rt_order = 471, rt_name = "inter-group-6-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_471();
  (* rt_role = "connection", rt_spec = "connection_472", rt_order = 472, rt_name = "inter-group-6-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_472();
  (* rt_role = "connection", rt_spec = "connection_473", rt_order = 473, rt_name = "inter-group-6-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_473();
  (* rt_role = "connection", rt_spec = "connection_474", rt_order = 474, rt_name = "inter-group-6-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_474();
  (* rt_role = "connection", rt_spec = "connection_475", rt_order = 475, rt_name = "inter-group-6-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_475();
  (* rt_role = "connection", rt_spec = "connection_476", rt_order = 476, rt_name = "inter-group-6-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_476();
  (* rt_role = "connection", rt_spec = "connection_477", rt_order = 477, rt_name = "inter-group-6-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_477();
  (* rt_role = "connection", rt_spec = "connection_478", rt_order = 478, rt_name = "inter-group-6-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_478();
  (* rt_role = "connection", rt_spec = "connection_479", rt_order = 479, rt_name = "inter-group-6-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_479();
  (* rt_role = "connection", rt_spec = "connection_480", rt_order = 480, rt_name = "inter-group-6-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_480();
  (* rt_role = "connection", rt_spec = "connection_481", rt_order = 481, rt_name = "inter-group-6-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_481();
  (* rt_role = "connection", rt_spec = "connection_482", rt_order = 482, rt_name = "inter-group-6-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_482();
  (* rt_role = "connection", rt_spec = "connection_483", rt_order = 483, rt_name = "inter-group-6-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_483();
  (* rt_role = "connection", rt_spec = "connection_484", rt_order = 484, rt_name = "inter-group-6-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_484();
  (* rt_role = "connection", rt_spec = "connection_485", rt_order = 485, rt_name = "inter-group-6-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_485();
  (* rt_role = "connection", rt_spec = "connection_486", rt_order = 486, rt_name = "inter-group-6-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_486();
  (* rt_role = "connection", rt_spec = "connection_487", rt_order = 487, rt_name = "inter-group-6-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_487();
  (* rt_role = "connection", rt_spec = "connection_488", rt_order = 488, rt_name = "inter-group-6-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_488();
  (* rt_role = "connection", rt_spec = "connection_489", rt_order = 489, rt_name = "inter-group-6-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_489();
  (* rt_role = "connection", rt_spec = "connection_490", rt_order = 490, rt_name = "inter-group-6-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_490();
  (* rt_role = "connection", rt_spec = "connection_491", rt_order = 491, rt_name = "inter-group-7-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_491();
  (* rt_role = "connection", rt_spec = "connection_492", rt_order = 492, rt_name = "inter-group-7-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_492();
  (* rt_role = "connection", rt_spec = "connection_493", rt_order = 493, rt_name = "inter-group-7-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_493();
  (* rt_role = "connection", rt_spec = "connection_494", rt_order = 494, rt_name = "inter-group-7-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_494();
  (* rt_role = "connection", rt_spec = "connection_495", rt_order = 495, rt_name = "inter-group-7-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_495();
  (* rt_role = "connection", rt_spec = "connection_496", rt_order = 496, rt_name = "inter-group-7-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_496();
  (* rt_role = "connection", rt_spec = "connection_497", rt_order = 497, rt_name = "inter-group-7-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_497();
  (* rt_role = "connection", rt_spec = "connection_498", rt_order = 498, rt_name = "inter-group-7-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_498();
  (* rt_role = "connection", rt_spec = "connection_499", rt_order = 499, rt_name = "inter-group-7-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_499();
  (* rt_role = "connection", rt_spec = "connection_500", rt_order = 500, rt_name = "inter-group-7-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_500();
  (* rt_role = "connection", rt_spec = "connection_501", rt_order = 501, rt_name = "inter-group-7-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_501();
  (* rt_role = "connection", rt_spec = "connection_502", rt_order = 502, rt_name = "inter-group-7-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_502();
  (* rt_role = "connection", rt_spec = "connection_503", rt_order = 503, rt_name = "inter-group-7-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_503();
  (* rt_role = "connection", rt_spec = "connection_504", rt_order = 504, rt_name = "inter-group-7-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_504();
  (* rt_role = "connection", rt_spec = "connection_505", rt_order = 505, rt_name = "inter-group-7-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_505();
  (* rt_role = "connection", rt_spec = "connection_506", rt_order = 506, rt_name = "inter-group-7-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_506();
  (* rt_role = "connection", rt_spec = "connection_507", rt_order = 507, rt_name = "inter-group-7-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_507();
  (* rt_role = "connection", rt_spec = "connection_508", rt_order = 508, rt_name = "inter-group-7-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_508();
  (* rt_role = "connection", rt_spec = "connection_509", rt_order = 509, rt_name = "inter-group-7-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_509();
  (* rt_role = "connection", rt_spec = "connection_510", rt_order = 510, rt_name = "inter-group-7-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_510();
  (* rt_role = "connection", rt_spec = "connection_511", rt_order = 511, rt_name = "inter-group-7-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_511();
  (* rt_role = "connection", rt_spec = "connection_512", rt_order = 512, rt_name = "inter-group-7-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_512();
  (* rt_role = "connection", rt_spec = "connection_513", rt_order = 513, rt_name = "inter-group-7-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_513();
  (* rt_role = "connection", rt_spec = "connection_514", rt_order = 514, rt_name = "inter-group-7-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_514();
  (* rt_role = "connection", rt_spec = "connection_515", rt_order = 515, rt_name = "inter-group-7-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_515();
  (* rt_role = "connection", rt_spec = "connection_516", rt_order = 516, rt_name = "inter-group-7-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_516();
  (* rt_role = "connection", rt_spec = "connection_517", rt_order = 517, rt_name = "inter-group-7-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_517();
  (* rt_role = "connection", rt_spec = "connection_518", rt_order = 518, rt_name = "inter-group-7-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_518();
  (* rt_role = "connection", rt_spec = "connection_519", rt_order = 519, rt_name = "inter-group-7-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_519();
  (* rt_role = "connection", rt_spec = "connection_520", rt_order = 520, rt_name = "inter-group-7-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_520();
  (* rt_role = "connection", rt_spec = "connection_521", rt_order = 521, rt_name = "inter-group-7-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_521();
  (* rt_role = "connection", rt_spec = "connection_522", rt_order = 522, rt_name = "inter-group-7-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_522();
  (* rt_role = "connection", rt_spec = "connection_523", rt_order = 523, rt_name = "inter-group-7-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_523();
  (* rt_role = "connection", rt_spec = "connection_524", rt_order = 524, rt_name = "inter-group-7-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_524();
  (* rt_role = "connection", rt_spec = "connection_525", rt_order = 525, rt_name = "inter-group-7-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_525();
  (* rt_role = "connection", rt_spec = "connection_526", rt_order = 526, rt_name = "inter-group-7-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_526();
  (* rt_role = "connection", rt_spec = "connection_527", rt_order = 527, rt_name = "inter-group-7-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_527();
  (* rt_role = "connection", rt_spec = "connection_528", rt_order = 528, rt_name = "inter-group-7-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_528();
  (* rt_role = "connection", rt_spec = "connection_529", rt_order = 529, rt_name = "inter-group-7-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_529();
  (* rt_role = "connection", rt_spec = "connection_530", rt_order = 530, rt_name = "inter-group-7-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_530();
  (* rt_role = "connection", rt_spec = "connection_531", rt_order = 531, rt_name = "inter-group-7-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_531();
  (* rt_role = "connection", rt_spec = "connection_532", rt_order = 532, rt_name = "inter-group-7-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_532();
  (* rt_role = "connection", rt_spec = "connection_533", rt_order = 533, rt_name = "inter-group-7-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_533();
  (* rt_role = "connection", rt_spec = "connection_534", rt_order = 534, rt_name = "inter-group-7-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_534();
  (* rt_role = "connection", rt_spec = "connection_535", rt_order = 535, rt_name = "inter-group-7-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_535();
  (* rt_role = "connection", rt_spec = "connection_536", rt_order = 536, rt_name = "inter-group-7-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_536();
  (* rt_role = "connection", rt_spec = "connection_537", rt_order = 537, rt_name = "inter-group-7-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_537();
  (* rt_role = "connection", rt_spec = "connection_538", rt_order = 538, rt_name = "inter-group-7-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_538();
  (* rt_role = "connection", rt_spec = "connection_539", rt_order = 539, rt_name = "inter-group-7-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_539();
  (* rt_role = "connection", rt_spec = "connection_540", rt_order = 540, rt_name = "inter-group-7-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_540();
  (* rt_role = "connection", rt_spec = "connection_541", rt_order = 541, rt_name = "inter-group-7-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_541();
  (* rt_role = "connection", rt_spec = "connection_542", rt_order = 542, rt_name = "inter-group-7-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_542();
  (* rt_role = "connection", rt_spec = "connection_543", rt_order = 543, rt_name = "inter-group-7-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_543();
  (* rt_role = "connection", rt_spec = "connection_544", rt_order = 544, rt_name = "inter-group-7-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_544();
  (* rt_role = "connection", rt_spec = "connection_545", rt_order = 545, rt_name = "inter-group-7-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_545();
  (* rt_role = "connection", rt_spec = "connection_546", rt_order = 546, rt_name = "inter-group-7-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_546();
  (* rt_role = "connection", rt_spec = "connection_547", rt_order = 547, rt_name = "inter-group-7-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_547();
  (* rt_role = "connection", rt_spec = "connection_548", rt_order = 548, rt_name = "inter-group-7-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_548();
  (* rt_role = "connection", rt_spec = "connection_549", rt_order = 549, rt_name = "inter-group-7-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_549();
  (* rt_role = "connection", rt_spec = "connection_550", rt_order = 550, rt_name = "inter-group-7-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_550();
  (* rt_role = "connection", rt_spec = "connection_551", rt_order = 551, rt_name = "inter-group-7-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_551();
  (* rt_role = "connection", rt_spec = "connection_552", rt_order = 552, rt_name = "inter-group-7-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_552();
  (* rt_role = "connection", rt_spec = "connection_553", rt_order = 553, rt_name = "inter-group-7-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_553();
  (* rt_role = "connection", rt_spec = "connection_554", rt_order = 554, rt_name = "inter-group-7-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_554();
  (* rt_role = "connection", rt_spec = "connection_555", rt_order = 555, rt_name = "inter-group-7-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_555();
  (* rt_role = "connection", rt_spec = "connection_556", rt_order = 556, rt_name = "inter-group-7-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_556();
  (* rt_role = "connection", rt_spec = "connection_557", rt_order = 557, rt_name = "inter-group-8-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_557();
  (* rt_role = "connection", rt_spec = "connection_558", rt_order = 558, rt_name = "inter-group-8-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_558();
  (* rt_role = "connection", rt_spec = "connection_559", rt_order = 559, rt_name = "inter-group-8-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_559();
  (* rt_role = "connection", rt_spec = "connection_560", rt_order = 560, rt_name = "inter-group-8-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_560();
  (* rt_role = "connection", rt_spec = "connection_561", rt_order = 561, rt_name = "inter-group-8-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_561();
  (* rt_role = "connection", rt_spec = "connection_562", rt_order = 562, rt_name = "inter-group-8-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_562();
  (* rt_role = "connection", rt_spec = "connection_563", rt_order = 563, rt_name = "inter-group-8-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_563();
  (* rt_role = "connection", rt_spec = "connection_564", rt_order = 564, rt_name = "inter-group-8-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_564();
  (* rt_role = "connection", rt_spec = "connection_565", rt_order = 565, rt_name = "inter-group-8-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_565();
  (* rt_role = "connection", rt_spec = "connection_566", rt_order = 566, rt_name = "inter-group-8-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_566();
  (* rt_role = "connection", rt_spec = "connection_567", rt_order = 567, rt_name = "inter-group-8-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_567();
  (* rt_role = "connection", rt_spec = "connection_568", rt_order = 568, rt_name = "inter-group-8-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_568();
  (* rt_role = "connection", rt_spec = "connection_569", rt_order = 569, rt_name = "inter-group-8-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_569();
  (* rt_role = "connection", rt_spec = "connection_570", rt_order = 570, rt_name = "inter-group-8-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_570();
  (* rt_role = "connection", rt_spec = "connection_571", rt_order = 571, rt_name = "inter-group-8-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_571();
  (* rt_role = "connection", rt_spec = "connection_572", rt_order = 572, rt_name = "inter-group-8-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_572();
  (* rt_role = "connection", rt_spec = "connection_573", rt_order = 573, rt_name = "inter-group-8-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_573();
  (* rt_role = "connection", rt_spec = "connection_574", rt_order = 574, rt_name = "inter-group-8-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_574();
  (* rt_role = "connection", rt_spec = "connection_575", rt_order = 575, rt_name = "inter-group-8-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_575();
  (* rt_role = "connection", rt_spec = "connection_576", rt_order = 576, rt_name = "inter-group-8-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_576();
  (* rt_role = "connection", rt_spec = "connection_577", rt_order = 577, rt_name = "inter-group-8-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_577();
  (* rt_role = "connection", rt_spec = "connection_578", rt_order = 578, rt_name = "inter-group-8-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_578();
  (* rt_role = "connection", rt_spec = "connection_579", rt_order = 579, rt_name = "inter-group-8-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_579();
  (* rt_role = "connection", rt_spec = "connection_580", rt_order = 580, rt_name = "inter-group-8-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_580();
  (* rt_role = "connection", rt_spec = "connection_581", rt_order = 581, rt_name = "inter-group-8-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_581();
  (* rt_role = "connection", rt_spec = "connection_582", rt_order = 582, rt_name = "inter-group-8-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_582();
  (* rt_role = "connection", rt_spec = "connection_583", rt_order = 583, rt_name = "inter-group-8-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_583();
  (* rt_role = "connection", rt_spec = "connection_584", rt_order = 584, rt_name = "inter-group-8-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_584();
  (* rt_role = "connection", rt_spec = "connection_585", rt_order = 585, rt_name = "inter-group-8-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_585();
  (* rt_role = "connection", rt_spec = "connection_586", rt_order = 586, rt_name = "inter-group-8-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_586();
  (* rt_role = "connection", rt_spec = "connection_587", rt_order = 587, rt_name = "inter-group-8-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_587();
  (* rt_role = "connection", rt_spec = "connection_588", rt_order = 588, rt_name = "inter-group-8-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_588();
  (* rt_role = "connection", rt_spec = "connection_589", rt_order = 589, rt_name = "inter-group-8-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_589();
  (* rt_role = "connection", rt_spec = "connection_590", rt_order = 590, rt_name = "inter-group-8-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_590();
  (* rt_role = "connection", rt_spec = "connection_591", rt_order = 591, rt_name = "inter-group-8-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_591();
  (* rt_role = "connection", rt_spec = "connection_592", rt_order = 592, rt_name = "inter-group-8-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_592();
  (* rt_role = "connection", rt_spec = "connection_593", rt_order = 593, rt_name = "inter-group-8-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_593();
  (* rt_role = "connection", rt_spec = "connection_594", rt_order = 594, rt_name = "inter-group-8-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_594();
  (* rt_role = "connection", rt_spec = "connection_595", rt_order = 595, rt_name = "inter-group-8-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_595();
  (* rt_role = "connection", rt_spec = "connection_596", rt_order = 596, rt_name = "inter-group-8-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_596();
  (* rt_role = "connection", rt_spec = "connection_597", rt_order = 597, rt_name = "inter-group-8-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_597();
  (* rt_role = "connection", rt_spec = "connection_598", rt_order = 598, rt_name = "inter-group-8-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_598();
  (* rt_role = "connection", rt_spec = "connection_599", rt_order = 599, rt_name = "inter-group-8-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_599();
  (* rt_role = "connection", rt_spec = "connection_600", rt_order = 600, rt_name = "inter-group-8-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_600();
  (* rt_role = "connection", rt_spec = "connection_601", rt_order = 601, rt_name = "inter-group-8-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_601();
  (* rt_role = "connection", rt_spec = "connection_602", rt_order = 602, rt_name = "inter-group-8-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_602();
  (* rt_role = "connection", rt_spec = "connection_603", rt_order = 603, rt_name = "inter-group-8-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_603();
  (* rt_role = "connection", rt_spec = "connection_604", rt_order = 604, rt_name = "inter-group-8-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_604();
  (* rt_role = "connection", rt_spec = "connection_605", rt_order = 605, rt_name = "inter-group-8-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_605();
  (* rt_role = "connection", rt_spec = "connection_606", rt_order = 606, rt_name = "inter-group-8-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_606();
  (* rt_role = "connection", rt_spec = "connection_607", rt_order = 607, rt_name = "inter-group-8-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_607();
  (* rt_role = "connection", rt_spec = "connection_608", rt_order = 608, rt_name = "inter-group-8-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_608();
  (* rt_role = "connection", rt_spec = "connection_609", rt_order = 609, rt_name = "inter-group-8-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_609();
  (* rt_role = "connection", rt_spec = "connection_610", rt_order = 610, rt_name = "inter-group-8-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_610();
  (* rt_role = "connection", rt_spec = "connection_611", rt_order = 611, rt_name = "inter-group-8-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_611();
  (* rt_role = "connection", rt_spec = "connection_612", rt_order = 612, rt_name = "inter-group-8-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_612();
  (* rt_role = "connection", rt_spec = "connection_613", rt_order = 613, rt_name = "inter-group-8-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_613();
  (* rt_role = "connection", rt_spec = "connection_614", rt_order = 614, rt_name = "inter-group-8-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_614();
  (* rt_role = "connection", rt_spec = "connection_615", rt_order = 615, rt_name = "inter-group-8-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_615();
  (* rt_role = "connection", rt_spec = "connection_616", rt_order = 616, rt_name = "inter-group-8-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_616();
  (* rt_role = "connection", rt_spec = "connection_617", rt_order = 617, rt_name = "inter-group-8-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_617();
  (* rt_role = "connection", rt_spec = "connection_618", rt_order = 618, rt_name = "inter-group-8-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_618();
  (* rt_role = "connection", rt_spec = "connection_619", rt_order = 619, rt_name = "inter-group-8-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_619();
  (* rt_role = "connection", rt_spec = "connection_620", rt_order = 620, rt_name = "inter-group-8-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_620();
  (* rt_role = "connection", rt_spec = "connection_621", rt_order = 621, rt_name = "inter-group-8-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_621();
  (* rt_role = "connection", rt_spec = "connection_622", rt_order = 622, rt_name = "inter-group-9-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_622();
  (* rt_role = "connection", rt_spec = "connection_623", rt_order = 623, rt_name = "inter-group-9-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_623();
  (* rt_role = "connection", rt_spec = "connection_624", rt_order = 624, rt_name = "inter-group-9-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_624();
  (* rt_role = "connection", rt_spec = "connection_625", rt_order = 625, rt_name = "inter-group-9-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_625();
  (* rt_role = "connection", rt_spec = "connection_626", rt_order = 626, rt_name = "inter-group-9-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_626();
  (* rt_role = "connection", rt_spec = "connection_627", rt_order = 627, rt_name = "inter-group-9-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_627();
  (* rt_role = "connection", rt_spec = "connection_628", rt_order = 628, rt_name = "inter-group-9-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_628();
  (* rt_role = "connection", rt_spec = "connection_629", rt_order = 629, rt_name = "inter-group-9-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_629();
  (* rt_role = "connection", rt_spec = "connection_630", rt_order = 630, rt_name = "inter-group-9-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_630();
  (* rt_role = "connection", rt_spec = "connection_631", rt_order = 631, rt_name = "inter-group-9-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_631();
  (* rt_role = "connection", rt_spec = "connection_632", rt_order = 632, rt_name = "inter-group-9-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_632();
  (* rt_role = "connection", rt_spec = "connection_633", rt_order = 633, rt_name = "inter-group-9-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_633();
  (* rt_role = "connection", rt_spec = "connection_634", rt_order = 634, rt_name = "inter-group-9-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_634();
  (* rt_role = "connection", rt_spec = "connection_635", rt_order = 635, rt_name = "inter-group-9-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_635();
  (* rt_role = "connection", rt_spec = "connection_636", rt_order = 636, rt_name = "inter-group-9-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_636();
  (* rt_role = "connection", rt_spec = "connection_637", rt_order = 637, rt_name = "inter-group-9-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_637();
  (* rt_role = "connection", rt_spec = "connection_638", rt_order = 638, rt_name = "inter-group-9-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_638();
  (* rt_role = "connection", rt_spec = "connection_639", rt_order = 639, rt_name = "inter-group-9-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_639();
  (* rt_role = "connection", rt_spec = "connection_640", rt_order = 640, rt_name = "inter-group-9-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_640();
  (* rt_role = "connection", rt_spec = "connection_641", rt_order = 641, rt_name = "inter-group-9-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_641();
  (* rt_role = "connection", rt_spec = "connection_642", rt_order = 642, rt_name = "inter-group-9-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_642();
  (* rt_role = "connection", rt_spec = "connection_643", rt_order = 643, rt_name = "inter-group-9-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_643();
  (* rt_role = "connection", rt_spec = "connection_644", rt_order = 644, rt_name = "inter-group-9-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_644();
  (* rt_role = "connection", rt_spec = "connection_645", rt_order = 645, rt_name = "inter-group-9-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_645();
  (* rt_role = "connection", rt_spec = "connection_646", rt_order = 646, rt_name = "inter-group-9-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_646();
  (* rt_role = "connection", rt_spec = "connection_647", rt_order = 647, rt_name = "inter-group-9-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_647();
  (* rt_role = "connection", rt_spec = "connection_648", rt_order = 648, rt_name = "inter-group-9-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_648();
  (* rt_role = "connection", rt_spec = "connection_649", rt_order = 649, rt_name = "inter-group-9-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_649();
  (* rt_role = "connection", rt_spec = "connection_650", rt_order = 650, rt_name = "inter-group-9-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_650();
  (* rt_role = "connection", rt_spec = "connection_651", rt_order = 651, rt_name = "inter-group-9-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_651();
  (* rt_role = "connection", rt_spec = "connection_652", rt_order = 652, rt_name = "inter-group-9-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_652();
  (* rt_role = "connection", rt_spec = "connection_653", rt_order = 653, rt_name = "inter-group-9-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_653();
  (* rt_role = "connection", rt_spec = "connection_654", rt_order = 654, rt_name = "inter-group-9-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_654();
  (* rt_role = "connection", rt_spec = "connection_655", rt_order = 655, rt_name = "inter-group-9-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_655();
  (* rt_role = "connection", rt_spec = "connection_656", rt_order = 656, rt_name = "inter-group-9-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_656();
  (* rt_role = "connection", rt_spec = "connection_657", rt_order = 657, rt_name = "inter-group-9-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_657();
  (* rt_role = "connection", rt_spec = "connection_658", rt_order = 658, rt_name = "inter-group-9-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_658();
  (* rt_role = "connection", rt_spec = "connection_659", rt_order = 659, rt_name = "inter-group-9-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_659();
  (* rt_role = "connection", rt_spec = "connection_660", rt_order = 660, rt_name = "inter-group-9-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_660();
  (* rt_role = "connection", rt_spec = "connection_661", rt_order = 661, rt_name = "inter-group-9-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_661();
  (* rt_role = "connection", rt_spec = "connection_662", rt_order = 662, rt_name = "inter-group-9-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_662();
  (* rt_role = "connection", rt_spec = "connection_663", rt_order = 663, rt_name = "inter-group-9-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_663();
  (* rt_role = "connection", rt_spec = "connection_664", rt_order = 664, rt_name = "inter-group-9-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_664();
  (* rt_role = "connection", rt_spec = "connection_665", rt_order = 665, rt_name = "inter-group-9-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_665();
  (* rt_role = "connection", rt_spec = "connection_666", rt_order = 666, rt_name = "inter-group-9-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_666();
  (* rt_role = "connection", rt_spec = "connection_667", rt_order = 667, rt_name = "inter-group-9-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_667();
  (* rt_role = "connection", rt_spec = "connection_668", rt_order = 668, rt_name = "inter-group-9-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_668();
  (* rt_role = "connection", rt_spec = "connection_669", rt_order = 669, rt_name = "inter-group-9-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_669();
  (* rt_role = "connection", rt_spec = "connection_670", rt_order = 670, rt_name = "inter-group-9-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_670();
  (* rt_role = "connection", rt_spec = "connection_671", rt_order = 671, rt_name = "inter-group-9-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_671();
  (* rt_role = "connection", rt_spec = "connection_672", rt_order = 672, rt_name = "inter-group-9-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_672();
  (* rt_role = "connection", rt_spec = "connection_673", rt_order = 673, rt_name = "inter-group-9-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_673();
  (* rt_role = "connection", rt_spec = "connection_674", rt_order = 674, rt_name = "inter-group-9-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_674();
  (* rt_role = "connection", rt_spec = "connection_675", rt_order = 675, rt_name = "inter-group-9-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_675();
  (* rt_role = "connection", rt_spec = "connection_676", rt_order = 676, rt_name = "inter-group-9-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_676();
  (* rt_role = "connection", rt_spec = "connection_677", rt_order = 677, rt_name = "inter-group-9-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_677();
  (* rt_role = "connection", rt_spec = "connection_678", rt_order = 678, rt_name = "inter-group-9-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_678();
  (* rt_role = "connection", rt_spec = "connection_679", rt_order = 679, rt_name = "inter-group-9-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_679();
  (* rt_role = "connection", rt_spec = "connection_680", rt_order = 680, rt_name = "inter-group-9-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_680();
  (* rt_role = "connection", rt_spec = "connection_681", rt_order = 681, rt_name = "inter-group-9-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_681();
  (* rt_role = "connection", rt_spec = "connection_682", rt_order = 682, rt_name = "inter-group-9-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_682();
  (* rt_role = "connection", rt_spec = "connection_683", rt_order = 683, rt_name = "inter-group-9-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_683();
  (* rt_role = "connection", rt_spec = "connection_684", rt_order = 684, rt_name = "inter-group-9-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_684();
  (* rt_role = "connection", rt_spec = "connection_685", rt_order = 685, rt_name = "inter-group-9-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_685();
  (* rt_role = "connection", rt_spec = "connection_686", rt_order = 686, rt_name = "inter-group-10-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_686();
  (* rt_role = "connection", rt_spec = "connection_687", rt_order = 687, rt_name = "inter-group-10-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_687();
  (* rt_role = "connection", rt_spec = "connection_688", rt_order = 688, rt_name = "inter-group-10-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_688();
  (* rt_role = "connection", rt_spec = "connection_689", rt_order = 689, rt_name = "inter-group-10-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_689();
  (* rt_role = "connection", rt_spec = "connection_690", rt_order = 690, rt_name = "inter-group-10-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_690();
  (* rt_role = "connection", rt_spec = "connection_691", rt_order = 691, rt_name = "inter-group-10-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_691();
  (* rt_role = "connection", rt_spec = "connection_692", rt_order = 692, rt_name = "inter-group-10-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_692();
  (* rt_role = "connection", rt_spec = "connection_693", rt_order = 693, rt_name = "inter-group-10-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_693();
  (* rt_role = "connection", rt_spec = "connection_694", rt_order = 694, rt_name = "inter-group-10-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_694();
  (* rt_role = "connection", rt_spec = "connection_695", rt_order = 695, rt_name = "inter-group-10-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_695();
  (* rt_role = "connection", rt_spec = "connection_696", rt_order = 696, rt_name = "inter-group-10-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_696();
  (* rt_role = "connection", rt_spec = "connection_697", rt_order = 697, rt_name = "inter-group-10-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_697();
  (* rt_role = "connection", rt_spec = "connection_698", rt_order = 698, rt_name = "inter-group-10-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_698();
  (* rt_role = "connection", rt_spec = "connection_699", rt_order = 699, rt_name = "inter-group-10-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_699();
  (* rt_role = "connection", rt_spec = "connection_700", rt_order = 700, rt_name = "inter-group-10-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_700();
  (* rt_role = "connection", rt_spec = "connection_701", rt_order = 701, rt_name = "inter-group-10-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_701();
  (* rt_role = "connection", rt_spec = "connection_702", rt_order = 702, rt_name = "inter-group-10-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_702();
  (* rt_role = "connection", rt_spec = "connection_703", rt_order = 703, rt_name = "inter-group-10-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_703();
  (* rt_role = "connection", rt_spec = "connection_704", rt_order = 704, rt_name = "inter-group-10-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_704();
  (* rt_role = "connection", rt_spec = "connection_705", rt_order = 705, rt_name = "inter-group-10-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_705();
  (* rt_role = "connection", rt_spec = "connection_706", rt_order = 706, rt_name = "inter-group-10-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_706();
  (* rt_role = "connection", rt_spec = "connection_707", rt_order = 707, rt_name = "inter-group-10-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_707();
  (* rt_role = "connection", rt_spec = "connection_708", rt_order = 708, rt_name = "inter-group-10-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_708();
  (* rt_role = "connection", rt_spec = "connection_709", rt_order = 709, rt_name = "inter-group-10-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_709();
  (* rt_role = "connection", rt_spec = "connection_710", rt_order = 710, rt_name = "inter-group-10-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_710();
  (* rt_role = "connection", rt_spec = "connection_711", rt_order = 711, rt_name = "inter-group-10-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_711();
  (* rt_role = "connection", rt_spec = "connection_712", rt_order = 712, rt_name = "inter-group-10-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_712();
  (* rt_role = "connection", rt_spec = "connection_713", rt_order = 713, rt_name = "inter-group-10-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_713();
  (* rt_role = "connection", rt_spec = "connection_714", rt_order = 714, rt_name = "inter-group-10-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_714();
  (* rt_role = "connection", rt_spec = "connection_715", rt_order = 715, rt_name = "inter-group-10-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_715();
  (* rt_role = "connection", rt_spec = "connection_716", rt_order = 716, rt_name = "inter-group-10-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_716();
  (* rt_role = "connection", rt_spec = "connection_717", rt_order = 717, rt_name = "inter-group-10-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_717();
  (* rt_role = "connection", rt_spec = "connection_718", rt_order = 718, rt_name = "inter-group-10-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_718();
  (* rt_role = "connection", rt_spec = "connection_719", rt_order = 719, rt_name = "inter-group-10-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_719();
  (* rt_role = "connection", rt_spec = "connection_720", rt_order = 720, rt_name = "inter-group-10-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_720();
  (* rt_role = "connection", rt_spec = "connection_721", rt_order = 721, rt_name = "inter-group-10-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_721();
  (* rt_role = "connection", rt_spec = "connection_722", rt_order = 722, rt_name = "inter-group-10-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_722();
  (* rt_role = "connection", rt_spec = "connection_723", rt_order = 723, rt_name = "inter-group-10-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_723();
  (* rt_role = "connection", rt_spec = "connection_724", rt_order = 724, rt_name = "inter-group-10-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_724();
  (* rt_role = "connection", rt_spec = "connection_725", rt_order = 725, rt_name = "inter-group-10-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_725();
  (* rt_role = "connection", rt_spec = "connection_726", rt_order = 726, rt_name = "inter-group-10-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_726();
  (* rt_role = "connection", rt_spec = "connection_727", rt_order = 727, rt_name = "inter-group-10-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_727();
  (* rt_role = "connection", rt_spec = "connection_728", rt_order = 728, rt_name = "inter-group-10-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_728();
  (* rt_role = "connection", rt_spec = "connection_729", rt_order = 729, rt_name = "inter-group-10-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_729();
  (* rt_role = "connection", rt_spec = "connection_730", rt_order = 730, rt_name = "inter-group-10-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_730();
  (* rt_role = "connection", rt_spec = "connection_731", rt_order = 731, rt_name = "inter-group-10-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_731();
  (* rt_role = "connection", rt_spec = "connection_732", rt_order = 732, rt_name = "inter-group-10-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_732();
  (* rt_role = "connection", rt_spec = "connection_733", rt_order = 733, rt_name = "inter-group-10-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_733();
  (* rt_role = "connection", rt_spec = "connection_734", rt_order = 734, rt_name = "inter-group-10-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_734();
  (* rt_role = "connection", rt_spec = "connection_735", rt_order = 735, rt_name = "inter-group-10-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_735();
  (* rt_role = "connection", rt_spec = "connection_736", rt_order = 736, rt_name = "inter-group-10-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_736();
  (* rt_role = "connection", rt_spec = "connection_737", rt_order = 737, rt_name = "inter-group-10-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_737();
  (* rt_role = "connection", rt_spec = "connection_738", rt_order = 738, rt_name = "inter-group-10-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_738();
  (* rt_role = "connection", rt_spec = "connection_739", rt_order = 739, rt_name = "inter-group-10-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_739();
  (* rt_role = "connection", rt_spec = "connection_740", rt_order = 740, rt_name = "inter-group-10-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_740();
  (* rt_role = "connection", rt_spec = "connection_741", rt_order = 741, rt_name = "inter-group-10-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_741();
  (* rt_role = "connection", rt_spec = "connection_742", rt_order = 742, rt_name = "inter-group-10-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_742();
  (* rt_role = "connection", rt_spec = "connection_743", rt_order = 743, rt_name = "inter-group-10-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_743();
  (* rt_role = "connection", rt_spec = "connection_744", rt_order = 744, rt_name = "inter-group-10-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_744();
  (* rt_role = "connection", rt_spec = "connection_745", rt_order = 745, rt_name = "inter-group-10-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_745();
  (* rt_role = "connection", rt_spec = "connection_746", rt_order = 746, rt_name = "inter-group-10-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_746();
  (* rt_role = "connection", rt_spec = "connection_747", rt_order = 747, rt_name = "inter-group-10-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_747();
  (* rt_role = "connection", rt_spec = "connection_748", rt_order = 748, rt_name = "inter-group-10-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_748();
  (* rt_role = "connection", rt_spec = "connection_749", rt_order = 749, rt_name = "inter-group-11-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_749();
  (* rt_role = "connection", rt_spec = "connection_750", rt_order = 750, rt_name = "inter-group-11-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_750();
  (* rt_role = "connection", rt_spec = "connection_751", rt_order = 751, rt_name = "inter-group-11-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_751();
  (* rt_role = "connection", rt_spec = "connection_752", rt_order = 752, rt_name = "inter-group-11-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_752();
  (* rt_role = "connection", rt_spec = "connection_753", rt_order = 753, rt_name = "inter-group-11-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_753();
  (* rt_role = "connection", rt_spec = "connection_754", rt_order = 754, rt_name = "inter-group-11-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_754();
  (* rt_role = "connection", rt_spec = "connection_755", rt_order = 755, rt_name = "inter-group-11-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_755();
  (* rt_role = "connection", rt_spec = "connection_756", rt_order = 756, rt_name = "inter-group-11-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_756();
  (* rt_role = "connection", rt_spec = "connection_757", rt_order = 757, rt_name = "inter-group-11-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_757();
  (* rt_role = "connection", rt_spec = "connection_758", rt_order = 758, rt_name = "inter-group-11-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_758();
  (* rt_role = "connection", rt_spec = "connection_759", rt_order = 759, rt_name = "inter-group-11-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_759();
  (* rt_role = "connection", rt_spec = "connection_760", rt_order = 760, rt_name = "inter-group-11-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_760();
  (* rt_role = "connection", rt_spec = "connection_761", rt_order = 761, rt_name = "inter-group-11-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_761();
  (* rt_role = "connection", rt_spec = "connection_762", rt_order = 762, rt_name = "inter-group-11-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_762();
  (* rt_role = "connection", rt_spec = "connection_763", rt_order = 763, rt_name = "inter-group-11-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_763();
  (* rt_role = "connection", rt_spec = "connection_764", rt_order = 764, rt_name = "inter-group-11-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_764();
  (* rt_role = "connection", rt_spec = "connection_765", rt_order = 765, rt_name = "inter-group-11-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_765();
  (* rt_role = "connection", rt_spec = "connection_766", rt_order = 766, rt_name = "inter-group-11-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_766();
  (* rt_role = "connection", rt_spec = "connection_767", rt_order = 767, rt_name = "inter-group-11-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_767();
  (* rt_role = "connection", rt_spec = "connection_768", rt_order = 768, rt_name = "inter-group-11-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_768();
  (* rt_role = "connection", rt_spec = "connection_769", rt_order = 769, rt_name = "inter-group-11-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_769();
  (* rt_role = "connection", rt_spec = "connection_770", rt_order = 770, rt_name = "inter-group-11-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_770();
  (* rt_role = "connection", rt_spec = "connection_771", rt_order = 771, rt_name = "inter-group-11-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_771();
  (* rt_role = "connection", rt_spec = "connection_772", rt_order = 772, rt_name = "inter-group-11-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_772();
  (* rt_role = "connection", rt_spec = "connection_773", rt_order = 773, rt_name = "inter-group-11-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_773();
  (* rt_role = "connection", rt_spec = "connection_774", rt_order = 774, rt_name = "inter-group-11-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_774();
  (* rt_role = "connection", rt_spec = "connection_775", rt_order = 775, rt_name = "inter-group-11-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_775();
  (* rt_role = "connection", rt_spec = "connection_776", rt_order = 776, rt_name = "inter-group-11-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_776();
  (* rt_role = "connection", rt_spec = "connection_777", rt_order = 777, rt_name = "inter-group-11-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_777();
  (* rt_role = "connection", rt_spec = "connection_778", rt_order = 778, rt_name = "inter-group-11-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_778();
  (* rt_role = "connection", rt_spec = "connection_779", rt_order = 779, rt_name = "inter-group-11-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_779();
  (* rt_role = "connection", rt_spec = "connection_780", rt_order = 780, rt_name = "inter-group-11-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_780();
  (* rt_role = "connection", rt_spec = "connection_781", rt_order = 781, rt_name = "inter-group-11-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_781();
  (* rt_role = "connection", rt_spec = "connection_782", rt_order = 782, rt_name = "inter-group-11-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_782();
  (* rt_role = "connection", rt_spec = "connection_783", rt_order = 783, rt_name = "inter-group-11-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_783();
  (* rt_role = "connection", rt_spec = "connection_784", rt_order = 784, rt_name = "inter-group-11-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_784();
  (* rt_role = "connection", rt_spec = "connection_785", rt_order = 785, rt_name = "inter-group-11-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_785();
  (* rt_role = "connection", rt_spec = "connection_786", rt_order = 786, rt_name = "inter-group-11-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_786();
  (* rt_role = "connection", rt_spec = "connection_787", rt_order = 787, rt_name = "inter-group-11-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_787();
  (* rt_role = "connection", rt_spec = "connection_788", rt_order = 788, rt_name = "inter-group-11-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_788();
  (* rt_role = "connection", rt_spec = "connection_789", rt_order = 789, rt_name = "inter-group-11-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_789();
  (* rt_role = "connection", rt_spec = "connection_790", rt_order = 790, rt_name = "inter-group-11-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_790();
  (* rt_role = "connection", rt_spec = "connection_791", rt_order = 791, rt_name = "inter-group-11-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_791();
  (* rt_role = "connection", rt_spec = "connection_792", rt_order = 792, rt_name = "inter-group-11-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_792();
  (* rt_role = "connection", rt_spec = "connection_793", rt_order = 793, rt_name = "inter-group-11-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_793();
  (* rt_role = "connection", rt_spec = "connection_794", rt_order = 794, rt_name = "inter-group-11-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_794();
  (* rt_role = "connection", rt_spec = "connection_795", rt_order = 795, rt_name = "inter-group-11-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_795();
  (* rt_role = "connection", rt_spec = "connection_796", rt_order = 796, rt_name = "inter-group-11-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_796();
  (* rt_role = "connection", rt_spec = "connection_797", rt_order = 797, rt_name = "inter-group-11-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_797();
  (* rt_role = "connection", rt_spec = "connection_798", rt_order = 798, rt_name = "inter-group-11-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_798();
  (* rt_role = "connection", rt_spec = "connection_799", rt_order = 799, rt_name = "inter-group-11-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_799();
  (* rt_role = "connection", rt_spec = "connection_800", rt_order = 800, rt_name = "inter-group-11-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_800();
  (* rt_role = "connection", rt_spec = "connection_801", rt_order = 801, rt_name = "inter-group-11-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_801();
  (* rt_role = "connection", rt_spec = "connection_802", rt_order = 802, rt_name = "inter-group-11-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_802();
  (* rt_role = "connection", rt_spec = "connection_803", rt_order = 803, rt_name = "inter-group-11-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_803();
  (* rt_role = "connection", rt_spec = "connection_804", rt_order = 804, rt_name = "inter-group-11-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_804();
  (* rt_role = "connection", rt_spec = "connection_805", rt_order = 805, rt_name = "inter-group-11-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_805();
  (* rt_role = "connection", rt_spec = "connection_806", rt_order = 806, rt_name = "inter-group-11-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_806();
  (* rt_role = "connection", rt_spec = "connection_807", rt_order = 807, rt_name = "inter-group-11-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_807();
  (* rt_role = "connection", rt_spec = "connection_808", rt_order = 808, rt_name = "inter-group-11-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_808();
  (* rt_role = "connection", rt_spec = "connection_809", rt_order = 809, rt_name = "inter-group-11-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_809();
  (* rt_role = "connection", rt_spec = "connection_810", rt_order = 810, rt_name = "inter-group-11-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_810();
  (* rt_role = "connection", rt_spec = "connection_811", rt_order = 811, rt_name = "inter-group-12-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_811();
  (* rt_role = "connection", rt_spec = "connection_812", rt_order = 812, rt_name = "inter-group-12-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_812();
  (* rt_role = "connection", rt_spec = "connection_813", rt_order = 813, rt_name = "inter-group-12-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_813();
  (* rt_role = "connection", rt_spec = "connection_814", rt_order = 814, rt_name = "inter-group-12-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_814();
  (* rt_role = "connection", rt_spec = "connection_815", rt_order = 815, rt_name = "inter-group-12-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_815();
  (* rt_role = "connection", rt_spec = "connection_816", rt_order = 816, rt_name = "inter-group-12-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_816();
  (* rt_role = "connection", rt_spec = "connection_817", rt_order = 817, rt_name = "inter-group-12-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_817();
  (* rt_role = "connection", rt_spec = "connection_818", rt_order = 818, rt_name = "inter-group-12-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_818();
  (* rt_role = "connection", rt_spec = "connection_819", rt_order = 819, rt_name = "inter-group-12-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_819();
  (* rt_role = "connection", rt_spec = "connection_820", rt_order = 820, rt_name = "inter-group-12-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_820();
  (* rt_role = "connection", rt_spec = "connection_821", rt_order = 821, rt_name = "inter-group-12-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_821();
  (* rt_role = "connection", rt_spec = "connection_822", rt_order = 822, rt_name = "inter-group-12-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_822();
  (* rt_role = "connection", rt_spec = "connection_823", rt_order = 823, rt_name = "inter-group-12-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_823();
  (* rt_role = "connection", rt_spec = "connection_824", rt_order = 824, rt_name = "inter-group-12-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_824();
  (* rt_role = "connection", rt_spec = "connection_825", rt_order = 825, rt_name = "inter-group-12-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_825();
  (* rt_role = "connection", rt_spec = "connection_826", rt_order = 826, rt_name = "inter-group-12-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_826();
  (* rt_role = "connection", rt_spec = "connection_827", rt_order = 827, rt_name = "inter-group-12-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_827();
  (* rt_role = "connection", rt_spec = "connection_828", rt_order = 828, rt_name = "inter-group-12-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_828();
  (* rt_role = "connection", rt_spec = "connection_829", rt_order = 829, rt_name = "inter-group-12-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_829();
  (* rt_role = "connection", rt_spec = "connection_830", rt_order = 830, rt_name = "inter-group-12-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_830();
  (* rt_role = "connection", rt_spec = "connection_831", rt_order = 831, rt_name = "inter-group-12-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_831();
  (* rt_role = "connection", rt_spec = "connection_832", rt_order = 832, rt_name = "inter-group-12-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_832();
  (* rt_role = "connection", rt_spec = "connection_833", rt_order = 833, rt_name = "inter-group-12-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_833();
  (* rt_role = "connection", rt_spec = "connection_834", rt_order = 834, rt_name = "inter-group-12-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_834();
  (* rt_role = "connection", rt_spec = "connection_835", rt_order = 835, rt_name = "inter-group-12-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_835();
  (* rt_role = "connection", rt_spec = "connection_836", rt_order = 836, rt_name = "inter-group-12-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_836();
  (* rt_role = "connection", rt_spec = "connection_837", rt_order = 837, rt_name = "inter-group-12-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_837();
  (* rt_role = "connection", rt_spec = "connection_838", rt_order = 838, rt_name = "inter-group-12-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_838();
  (* rt_role = "connection", rt_spec = "connection_839", rt_order = 839, rt_name = "inter-group-12-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_839();
  (* rt_role = "connection", rt_spec = "connection_840", rt_order = 840, rt_name = "inter-group-12-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_840();
  (* rt_role = "connection", rt_spec = "connection_841", rt_order = 841, rt_name = "inter-group-12-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_841();
  (* rt_role = "connection", rt_spec = "connection_842", rt_order = 842, rt_name = "inter-group-12-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_842();
  (* rt_role = "connection", rt_spec = "connection_843", rt_order = 843, rt_name = "inter-group-12-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_843();
  (* rt_role = "connection", rt_spec = "connection_844", rt_order = 844, rt_name = "inter-group-12-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_844();
  (* rt_role = "connection", rt_spec = "connection_845", rt_order = 845, rt_name = "inter-group-12-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_845();
  (* rt_role = "connection", rt_spec = "connection_846", rt_order = 846, rt_name = "inter-group-12-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_846();
  (* rt_role = "connection", rt_spec = "connection_847", rt_order = 847, rt_name = "inter-group-12-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_847();
  (* rt_role = "connection", rt_spec = "connection_848", rt_order = 848, rt_name = "inter-group-12-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_848();
  (* rt_role = "connection", rt_spec = "connection_849", rt_order = 849, rt_name = "inter-group-12-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_849();
  (* rt_role = "connection", rt_spec = "connection_850", rt_order = 850, rt_name = "inter-group-12-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_850();
  (* rt_role = "connection", rt_spec = "connection_851", rt_order = 851, rt_name = "inter-group-12-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_851();
  (* rt_role = "connection", rt_spec = "connection_852", rt_order = 852, rt_name = "inter-group-12-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_852();
  (* rt_role = "connection", rt_spec = "connection_853", rt_order = 853, rt_name = "inter-group-12-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_853();
  (* rt_role = "connection", rt_spec = "connection_854", rt_order = 854, rt_name = "inter-group-12-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_854();
  (* rt_role = "connection", rt_spec = "connection_855", rt_order = 855, rt_name = "inter-group-12-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_855();
  (* rt_role = "connection", rt_spec = "connection_856", rt_order = 856, rt_name = "inter-group-12-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_856();
  (* rt_role = "connection", rt_spec = "connection_857", rt_order = 857, rt_name = "inter-group-12-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_857();
  (* rt_role = "connection", rt_spec = "connection_858", rt_order = 858, rt_name = "inter-group-12-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_858();
  (* rt_role = "connection", rt_spec = "connection_859", rt_order = 859, rt_name = "inter-group-12-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_859();
  (* rt_role = "connection", rt_spec = "connection_860", rt_order = 860, rt_name = "inter-group-12-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_860();
  (* rt_role = "connection", rt_spec = "connection_861", rt_order = 861, rt_name = "inter-group-12-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_861();
  (* rt_role = "connection", rt_spec = "connection_862", rt_order = 862, rt_name = "inter-group-12-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_862();
  (* rt_role = "connection", rt_spec = "connection_863", rt_order = 863, rt_name = "inter-group-12-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_863();
  (* rt_role = "connection", rt_spec = "connection_864", rt_order = 864, rt_name = "inter-group-12-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_864();
  (* rt_role = "connection", rt_spec = "connection_865", rt_order = 865, rt_name = "inter-group-12-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_865();
  (* rt_role = "connection", rt_spec = "connection_866", rt_order = 866, rt_name = "inter-group-12-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_866();
  (* rt_role = "connection", rt_spec = "connection_867", rt_order = 867, rt_name = "inter-group-12-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_867();
  (* rt_role = "connection", rt_spec = "connection_868", rt_order = 868, rt_name = "inter-group-12-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_868();
  (* rt_role = "connection", rt_spec = "connection_869", rt_order = 869, rt_name = "inter-group-12-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_869();
  (* rt_role = "connection", rt_spec = "connection_870", rt_order = 870, rt_name = "inter-group-12-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_870();
  (* rt_role = "connection", rt_spec = "connection_871", rt_order = 871, rt_name = "inter-group-12-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_871();
  (* rt_role = "connection", rt_spec = "connection_872", rt_order = 872, rt_name = "inter-group-13-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_872();
  (* rt_role = "connection", rt_spec = "connection_873", rt_order = 873, rt_name = "inter-group-13-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_873();
  (* rt_role = "connection", rt_spec = "connection_874", rt_order = 874, rt_name = "inter-group-13-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_874();
  (* rt_role = "connection", rt_spec = "connection_875", rt_order = 875, rt_name = "inter-group-13-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_875();
  (* rt_role = "connection", rt_spec = "connection_876", rt_order = 876, rt_name = "inter-group-13-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_876();
  (* rt_role = "connection", rt_spec = "connection_877", rt_order = 877, rt_name = "inter-group-13-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_877();
  (* rt_role = "connection", rt_spec = "connection_878", rt_order = 878, rt_name = "inter-group-13-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_878();
  (* rt_role = "connection", rt_spec = "connection_879", rt_order = 879, rt_name = "inter-group-13-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_879();
  (* rt_role = "connection", rt_spec = "connection_880", rt_order = 880, rt_name = "inter-group-13-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_880();
  (* rt_role = "connection", rt_spec = "connection_881", rt_order = 881, rt_name = "inter-group-13-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_881();
  (* rt_role = "connection", rt_spec = "connection_882", rt_order = 882, rt_name = "inter-group-13-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_882();
  (* rt_role = "connection", rt_spec = "connection_883", rt_order = 883, rt_name = "inter-group-13-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_883();
  (* rt_role = "connection", rt_spec = "connection_884", rt_order = 884, rt_name = "inter-group-13-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_884();
  (* rt_role = "connection", rt_spec = "connection_885", rt_order = 885, rt_name = "inter-group-13-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_885();
  (* rt_role = "connection", rt_spec = "connection_886", rt_order = 886, rt_name = "inter-group-13-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_886();
  (* rt_role = "connection", rt_spec = "connection_887", rt_order = 887, rt_name = "inter-group-13-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_887();
  (* rt_role = "connection", rt_spec = "connection_888", rt_order = 888, rt_name = "inter-group-13-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_888();
  (* rt_role = "connection", rt_spec = "connection_889", rt_order = 889, rt_name = "inter-group-13-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_889();
  (* rt_role = "connection", rt_spec = "connection_890", rt_order = 890, rt_name = "inter-group-13-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_890();
  (* rt_role = "connection", rt_spec = "connection_891", rt_order = 891, rt_name = "inter-group-13-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_891();
  (* rt_role = "connection", rt_spec = "connection_892", rt_order = 892, rt_name = "inter-group-13-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_892();
  (* rt_role = "connection", rt_spec = "connection_893", rt_order = 893, rt_name = "inter-group-13-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_893();
  (* rt_role = "connection", rt_spec = "connection_894", rt_order = 894, rt_name = "inter-group-13-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_894();
  (* rt_role = "connection", rt_spec = "connection_895", rt_order = 895, rt_name = "inter-group-13-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_895();
  (* rt_role = "connection", rt_spec = "connection_896", rt_order = 896, rt_name = "inter-group-13-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_896();
  (* rt_role = "connection", rt_spec = "connection_897", rt_order = 897, rt_name = "inter-group-13-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_897();
  (* rt_role = "connection", rt_spec = "connection_898", rt_order = 898, rt_name = "inter-group-13-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_898();
  (* rt_role = "connection", rt_spec = "connection_899", rt_order = 899, rt_name = "inter-group-13-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_899();
  (* rt_role = "connection", rt_spec = "connection_900", rt_order = 900, rt_name = "inter-group-13-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_900();
  (* rt_role = "connection", rt_spec = "connection_901", rt_order = 901, rt_name = "inter-group-13-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_901();
  (* rt_role = "connection", rt_spec = "connection_902", rt_order = 902, rt_name = "inter-group-13-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_902();
  (* rt_role = "connection", rt_spec = "connection_903", rt_order = 903, rt_name = "inter-group-13-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_903();
  (* rt_role = "connection", rt_spec = "connection_904", rt_order = 904, rt_name = "inter-group-13-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_904();
  (* rt_role = "connection", rt_spec = "connection_905", rt_order = 905, rt_name = "inter-group-13-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_905();
  (* rt_role = "connection", rt_spec = "connection_906", rt_order = 906, rt_name = "inter-group-13-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_906();
  (* rt_role = "connection", rt_spec = "connection_907", rt_order = 907, rt_name = "inter-group-13-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_907();
  (* rt_role = "connection", rt_spec = "connection_908", rt_order = 908, rt_name = "inter-group-13-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_908();
  (* rt_role = "connection", rt_spec = "connection_909", rt_order = 909, rt_name = "inter-group-13-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_909();
  (* rt_role = "connection", rt_spec = "connection_910", rt_order = 910, rt_name = "inter-group-13-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_910();
  (* rt_role = "connection", rt_spec = "connection_911", rt_order = 911, rt_name = "inter-group-13-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_911();
  (* rt_role = "connection", rt_spec = "connection_912", rt_order = 912, rt_name = "inter-group-13-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_912();
  (* rt_role = "connection", rt_spec = "connection_913", rt_order = 913, rt_name = "inter-group-13-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_913();
  (* rt_role = "connection", rt_spec = "connection_914", rt_order = 914, rt_name = "inter-group-13-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_914();
  (* rt_role = "connection", rt_spec = "connection_915", rt_order = 915, rt_name = "inter-group-13-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_915();
  (* rt_role = "connection", rt_spec = "connection_916", rt_order = 916, rt_name = "inter-group-13-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_916();
  (* rt_role = "connection", rt_spec = "connection_917", rt_order = 917, rt_name = "inter-group-13-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_917();
  (* rt_role = "connection", rt_spec = "connection_918", rt_order = 918, rt_name = "inter-group-13-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_918();
  (* rt_role = "connection", rt_spec = "connection_919", rt_order = 919, rt_name = "inter-group-13-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_919();
  (* rt_role = "connection", rt_spec = "connection_920", rt_order = 920, rt_name = "inter-group-13-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_920();
  (* rt_role = "connection", rt_spec = "connection_921", rt_order = 921, rt_name = "inter-group-13-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_921();
  (* rt_role = "connection", rt_spec = "connection_922", rt_order = 922, rt_name = "inter-group-13-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_922();
  (* rt_role = "connection", rt_spec = "connection_923", rt_order = 923, rt_name = "inter-group-13-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_923();
  (* rt_role = "connection", rt_spec = "connection_924", rt_order = 924, rt_name = "inter-group-13-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_924();
  (* rt_role = "connection", rt_spec = "connection_925", rt_order = 925, rt_name = "inter-group-13-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_925();
  (* rt_role = "connection", rt_spec = "connection_926", rt_order = 926, rt_name = "inter-group-13-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_926();
  (* rt_role = "connection", rt_spec = "connection_927", rt_order = 927, rt_name = "inter-group-13-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_927();
  (* rt_role = "connection", rt_spec = "connection_928", rt_order = 928, rt_name = "inter-group-13-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_928();
  (* rt_role = "connection", rt_spec = "connection_929", rt_order = 929, rt_name = "inter-group-13-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_929();
  (* rt_role = "connection", rt_spec = "connection_930", rt_order = 930, rt_name = "inter-group-13-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_930();
  (* rt_role = "connection", rt_spec = "connection_931", rt_order = 931, rt_name = "inter-group-13-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_931();
  (* rt_role = "connection", rt_spec = "connection_932", rt_order = 932, rt_name = "inter-group-14-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_932();
  (* rt_role = "connection", rt_spec = "connection_933", rt_order = 933, rt_name = "inter-group-14-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_933();
  (* rt_role = "connection", rt_spec = "connection_934", rt_order = 934, rt_name = "inter-group-14-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_934();
  (* rt_role = "connection", rt_spec = "connection_935", rt_order = 935, rt_name = "inter-group-14-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_935();
  (* rt_role = "connection", rt_spec = "connection_936", rt_order = 936, rt_name = "inter-group-14-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_936();
  (* rt_role = "connection", rt_spec = "connection_937", rt_order = 937, rt_name = "inter-group-14-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_937();
  (* rt_role = "connection", rt_spec = "connection_938", rt_order = 938, rt_name = "inter-group-14-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_938();
  (* rt_role = "connection", rt_spec = "connection_939", rt_order = 939, rt_name = "inter-group-14-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_939();
  (* rt_role = "connection", rt_spec = "connection_940", rt_order = 940, rt_name = "inter-group-14-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_940();
  (* rt_role = "connection", rt_spec = "connection_941", rt_order = 941, rt_name = "inter-group-14-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_941();
  (* rt_role = "connection", rt_spec = "connection_942", rt_order = 942, rt_name = "inter-group-14-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_942();
  (* rt_role = "connection", rt_spec = "connection_943", rt_order = 943, rt_name = "inter-group-14-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_943();
  (* rt_role = "connection", rt_spec = "connection_944", rt_order = 944, rt_name = "inter-group-14-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_944();
  (* rt_role = "connection", rt_spec = "connection_945", rt_order = 945, rt_name = "inter-group-14-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_945();
  (* rt_role = "connection", rt_spec = "connection_946", rt_order = 946, rt_name = "inter-group-14-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_946();
  (* rt_role = "connection", rt_spec = "connection_947", rt_order = 947, rt_name = "inter-group-14-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_947();
  (* rt_role = "connection", rt_spec = "connection_948", rt_order = 948, rt_name = "inter-group-14-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_948();
  (* rt_role = "connection", rt_spec = "connection_949", rt_order = 949, rt_name = "inter-group-14-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_949();
  (* rt_role = "connection", rt_spec = "connection_950", rt_order = 950, rt_name = "inter-group-14-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_950();
  (* rt_role = "connection", rt_spec = "connection_951", rt_order = 951, rt_name = "inter-group-14-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_951();
  (* rt_role = "connection", rt_spec = "connection_952", rt_order = 952, rt_name = "inter-group-14-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_952();
  (* rt_role = "connection", rt_spec = "connection_953", rt_order = 953, rt_name = "inter-group-14-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_953();
  (* rt_role = "connection", rt_spec = "connection_954", rt_order = 954, rt_name = "inter-group-14-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_954();
  (* rt_role = "connection", rt_spec = "connection_955", rt_order = 955, rt_name = "inter-group-14-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_955();
  (* rt_role = "connection", rt_spec = "connection_956", rt_order = 956, rt_name = "inter-group-14-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_956();
  (* rt_role = "connection", rt_spec = "connection_957", rt_order = 957, rt_name = "inter-group-14-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_957();
  (* rt_role = "connection", rt_spec = "connection_958", rt_order = 958, rt_name = "inter-group-14-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_958();
  (* rt_role = "connection", rt_spec = "connection_959", rt_order = 959, rt_name = "inter-group-14-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_959();
  (* rt_role = "connection", rt_spec = "connection_960", rt_order = 960, rt_name = "inter-group-14-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_960();
  (* rt_role = "connection", rt_spec = "connection_961", rt_order = 961, rt_name = "inter-group-14-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_961();
  (* rt_role = "connection", rt_spec = "connection_962", rt_order = 962, rt_name = "inter-group-14-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_962();
  (* rt_role = "connection", rt_spec = "connection_963", rt_order = 963, rt_name = "inter-group-14-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_963();
  (* rt_role = "connection", rt_spec = "connection_964", rt_order = 964, rt_name = "inter-group-14-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_964();
  (* rt_role = "connection", rt_spec = "connection_965", rt_order = 965, rt_name = "inter-group-14-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_965();
  (* rt_role = "connection", rt_spec = "connection_966", rt_order = 966, rt_name = "inter-group-14-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_966();
  (* rt_role = "connection", rt_spec = "connection_967", rt_order = 967, rt_name = "inter-group-14-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_967();
  (* rt_role = "connection", rt_spec = "connection_968", rt_order = 968, rt_name = "inter-group-14-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_968();
  (* rt_role = "connection", rt_spec = "connection_969", rt_order = 969, rt_name = "inter-group-14-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_969();
  (* rt_role = "connection", rt_spec = "connection_970", rt_order = 970, rt_name = "inter-group-14-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_970();
  (* rt_role = "connection", rt_spec = "connection_971", rt_order = 971, rt_name = "inter-group-14-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_971();
  (* rt_role = "connection", rt_spec = "connection_972", rt_order = 972, rt_name = "inter-group-14-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_972();
  (* rt_role = "connection", rt_spec = "connection_973", rt_order = 973, rt_name = "inter-group-14-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_973();
  (* rt_role = "connection", rt_spec = "connection_974", rt_order = 974, rt_name = "inter-group-14-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_974();
  (* rt_role = "connection", rt_spec = "connection_975", rt_order = 975, rt_name = "inter-group-14-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_975();
  (* rt_role = "connection", rt_spec = "connection_976", rt_order = 976, rt_name = "inter-group-14-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_976();
  (* rt_role = "connection", rt_spec = "connection_977", rt_order = 977, rt_name = "inter-group-14-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_977();
  (* rt_role = "connection", rt_spec = "connection_978", rt_order = 978, rt_name = "inter-group-14-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_978();
  (* rt_role = "connection", rt_spec = "connection_979", rt_order = 979, rt_name = "inter-group-14-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_979();
  (* rt_role = "connection", rt_spec = "connection_980", rt_order = 980, rt_name = "inter-group-14-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_980();
  (* rt_role = "connection", rt_spec = "connection_981", rt_order = 981, rt_name = "inter-group-14-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_981();
  (* rt_role = "connection", rt_spec = "connection_982", rt_order = 982, rt_name = "inter-group-14-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_982();
  (* rt_role = "connection", rt_spec = "connection_983", rt_order = 983, rt_name = "inter-group-14-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_983();
  (* rt_role = "connection", rt_spec = "connection_984", rt_order = 984, rt_name = "inter-group-14-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_984();
  (* rt_role = "connection", rt_spec = "connection_985", rt_order = 985, rt_name = "inter-group-14-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_985();
  (* rt_role = "connection", rt_spec = "connection_986", rt_order = 986, rt_name = "inter-group-14-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_986();
  (* rt_role = "connection", rt_spec = "connection_987", rt_order = 987, rt_name = "inter-group-14-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_987();
  (* rt_role = "connection", rt_spec = "connection_988", rt_order = 988, rt_name = "inter-group-14-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_988();
  (* rt_role = "connection", rt_spec = "connection_989", rt_order = 989, rt_name = "inter-group-14-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_989();
  (* rt_role = "connection", rt_spec = "connection_990", rt_order = 990, rt_name = "inter-group-14-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_990();
  (* rt_role = "connection", rt_spec = "connection_991", rt_order = 991, rt_name = "inter-group-15-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_991();
  (* rt_role = "connection", rt_spec = "connection_992", rt_order = 992, rt_name = "inter-group-15-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_992();
  (* rt_role = "connection", rt_spec = "connection_993", rt_order = 993, rt_name = "inter-group-15-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_993();
  (* rt_role = "connection", rt_spec = "connection_994", rt_order = 994, rt_name = "inter-group-15-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_994();
  (* rt_role = "connection", rt_spec = "connection_995", rt_order = 995, rt_name = "inter-group-15-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_995();
  (* rt_role = "connection", rt_spec = "connection_996", rt_order = 996, rt_name = "inter-group-15-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_996();
  (* rt_role = "connection", rt_spec = "connection_997", rt_order = 997, rt_name = "inter-group-15-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_997();
  (* rt_role = "connection", rt_spec = "connection_998", rt_order = 998, rt_name = "inter-group-15-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_998();
  (* rt_role = "connection", rt_spec = "connection_999", rt_order = 999, rt_name = "inter-group-15-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_999();
  (* rt_role = "connection", rt_spec = "connection_1000", rt_order = 1000, rt_name = "inter-group-15-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1000();
  (* rt_role = "connection", rt_spec = "connection_1001", rt_order = 1001, rt_name = "inter-group-15-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1001();
  (* rt_role = "connection", rt_spec = "connection_1002", rt_order = 1002, rt_name = "inter-group-15-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1002();
  (* rt_role = "connection", rt_spec = "connection_1003", rt_order = 1003, rt_name = "inter-group-15-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1003();
  (* rt_role = "connection", rt_spec = "connection_1004", rt_order = 1004, rt_name = "inter-group-15-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1004();
  (* rt_role = "connection", rt_spec = "connection_1005", rt_order = 1005, rt_name = "inter-group-15-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1005();
  (* rt_role = "connection", rt_spec = "connection_1006", rt_order = 1006, rt_name = "inter-group-15-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1006();
  (* rt_role = "connection", rt_spec = "connection_1007", rt_order = 1007, rt_name = "inter-group-15-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1007();
  (* rt_role = "connection", rt_spec = "connection_1008", rt_order = 1008, rt_name = "inter-group-15-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1008();
  (* rt_role = "connection", rt_spec = "connection_1009", rt_order = 1009, rt_name = "inter-group-15-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1009();
  (* rt_role = "connection", rt_spec = "connection_1010", rt_order = 1010, rt_name = "inter-group-15-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1010();
  (* rt_role = "connection", rt_spec = "connection_1011", rt_order = 1011, rt_name = "inter-group-15-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1011();
  (* rt_role = "connection", rt_spec = "connection_1012", rt_order = 1012, rt_name = "inter-group-15-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1012();
  (* rt_role = "connection", rt_spec = "connection_1013", rt_order = 1013, rt_name = "inter-group-15-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1013();
  (* rt_role = "connection", rt_spec = "connection_1014", rt_order = 1014, rt_name = "inter-group-15-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1014();
  (* rt_role = "connection", rt_spec = "connection_1015", rt_order = 1015, rt_name = "inter-group-15-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1015();
  (* rt_role = "connection", rt_spec = "connection_1016", rt_order = 1016, rt_name = "inter-group-15-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1016();
  (* rt_role = "connection", rt_spec = "connection_1017", rt_order = 1017, rt_name = "inter-group-15-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1017();
  (* rt_role = "connection", rt_spec = "connection_1018", rt_order = 1018, rt_name = "inter-group-15-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1018();
  (* rt_role = "connection", rt_spec = "connection_1019", rt_order = 1019, rt_name = "inter-group-15-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1019();
  (* rt_role = "connection", rt_spec = "connection_1020", rt_order = 1020, rt_name = "inter-group-15-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1020();
  (* rt_role = "connection", rt_spec = "connection_1021", rt_order = 1021, rt_name = "inter-group-15-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1021();
  (* rt_role = "connection", rt_spec = "connection_1022", rt_order = 1022, rt_name = "inter-group-15-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1022();
  (* rt_role = "connection", rt_spec = "connection_1023", rt_order = 1023, rt_name = "inter-group-15-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1023();
  (* rt_role = "connection", rt_spec = "connection_1024", rt_order = 1024, rt_name = "inter-group-15-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1024();
  (* rt_role = "connection", rt_spec = "connection_1025", rt_order = 1025, rt_name = "inter-group-15-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1025();
  (* rt_role = "connection", rt_spec = "connection_1026", rt_order = 1026, rt_name = "inter-group-15-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1026();
  (* rt_role = "connection", rt_spec = "connection_1027", rt_order = 1027, rt_name = "inter-group-15-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1027();
  (* rt_role = "connection", rt_spec = "connection_1028", rt_order = 1028, rt_name = "inter-group-15-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1028();
  (* rt_role = "connection", rt_spec = "connection_1029", rt_order = 1029, rt_name = "inter-group-15-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1029();
  (* rt_role = "connection", rt_spec = "connection_1030", rt_order = 1030, rt_name = "inter-group-15-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1030();
  (* rt_role = "connection", rt_spec = "connection_1031", rt_order = 1031, rt_name = "inter-group-15-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1031();
  (* rt_role = "connection", rt_spec = "connection_1032", rt_order = 1032, rt_name = "inter-group-15-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1032();
  (* rt_role = "connection", rt_spec = "connection_1033", rt_order = 1033, rt_name = "inter-group-15-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1033();
  (* rt_role = "connection", rt_spec = "connection_1034", rt_order = 1034, rt_name = "inter-group-15-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1034();
  (* rt_role = "connection", rt_spec = "connection_1035", rt_order = 1035, rt_name = "inter-group-15-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1035();
  (* rt_role = "connection", rt_spec = "connection_1036", rt_order = 1036, rt_name = "inter-group-15-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1036();
  (* rt_role = "connection", rt_spec = "connection_1037", rt_order = 1037, rt_name = "inter-group-15-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1037();
  (* rt_role = "connection", rt_spec = "connection_1038", rt_order = 1038, rt_name = "inter-group-15-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1038();
  (* rt_role = "connection", rt_spec = "connection_1039", rt_order = 1039, rt_name = "inter-group-15-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1039();
  (* rt_role = "connection", rt_spec = "connection_1040", rt_order = 1040, rt_name = "inter-group-15-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1040();
  (* rt_role = "connection", rt_spec = "connection_1041", rt_order = 1041, rt_name = "inter-group-15-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1041();
  (* rt_role = "connection", rt_spec = "connection_1042", rt_order = 1042, rt_name = "inter-group-15-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1042();
  (* rt_role = "connection", rt_spec = "connection_1043", rt_order = 1043, rt_name = "inter-group-15-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1043();
  (* rt_role = "connection", rt_spec = "connection_1044", rt_order = 1044, rt_name = "inter-group-15-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1044();
  (* rt_role = "connection", rt_spec = "connection_1045", rt_order = 1045, rt_name = "inter-group-15-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1045();
  (* rt_role = "connection", rt_spec = "connection_1046", rt_order = 1046, rt_name = "inter-group-15-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1046();
  (* rt_role = "connection", rt_spec = "connection_1047", rt_order = 1047, rt_name = "inter-group-15-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1047();
  (* rt_role = "connection", rt_spec = "connection_1048", rt_order = 1048, rt_name = "inter-group-15-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1048();
  (* rt_role = "connection", rt_spec = "connection_1049", rt_order = 1049, rt_name = "inter-group-16-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1049();
  (* rt_role = "connection", rt_spec = "connection_1050", rt_order = 1050, rt_name = "inter-group-16-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1050();
  (* rt_role = "connection", rt_spec = "connection_1051", rt_order = 1051, rt_name = "inter-group-16-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1051();
  (* rt_role = "connection", rt_spec = "connection_1052", rt_order = 1052, rt_name = "inter-group-16-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1052();
  (* rt_role = "connection", rt_spec = "connection_1053", rt_order = 1053, rt_name = "inter-group-16-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1053();
  (* rt_role = "connection", rt_spec = "connection_1054", rt_order = 1054, rt_name = "inter-group-16-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1054();
  (* rt_role = "connection", rt_spec = "connection_1055", rt_order = 1055, rt_name = "inter-group-16-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1055();
  (* rt_role = "connection", rt_spec = "connection_1056", rt_order = 1056, rt_name = "inter-group-16-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1056();
  (* rt_role = "connection", rt_spec = "connection_1057", rt_order = 1057, rt_name = "inter-group-16-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1057();
  (* rt_role = "connection", rt_spec = "connection_1058", rt_order = 1058, rt_name = "inter-group-16-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1058();
  (* rt_role = "connection", rt_spec = "connection_1059", rt_order = 1059, rt_name = "inter-group-16-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1059();
  (* rt_role = "connection", rt_spec = "connection_1060", rt_order = 1060, rt_name = "inter-group-16-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1060();
  (* rt_role = "connection", rt_spec = "connection_1061", rt_order = 1061, rt_name = "inter-group-16-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1061();
  (* rt_role = "connection", rt_spec = "connection_1062", rt_order = 1062, rt_name = "inter-group-16-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1062();
  (* rt_role = "connection", rt_spec = "connection_1063", rt_order = 1063, rt_name = "inter-group-16-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1063();
  (* rt_role = "connection", rt_spec = "connection_1064", rt_order = 1064, rt_name = "inter-group-16-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1064();
  (* rt_role = "connection", rt_spec = "connection_1065", rt_order = 1065, rt_name = "inter-group-16-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1065();
  (* rt_role = "connection", rt_spec = "connection_1066", rt_order = 1066, rt_name = "inter-group-16-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1066();
  (* rt_role = "connection", rt_spec = "connection_1067", rt_order = 1067, rt_name = "inter-group-16-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1067();
  (* rt_role = "connection", rt_spec = "connection_1068", rt_order = 1068, rt_name = "inter-group-16-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1068();
  (* rt_role = "connection", rt_spec = "connection_1069", rt_order = 1069, rt_name = "inter-group-16-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1069();
  (* rt_role = "connection", rt_spec = "connection_1070", rt_order = 1070, rt_name = "inter-group-16-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1070();
  (* rt_role = "connection", rt_spec = "connection_1071", rt_order = 1071, rt_name = "inter-group-16-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1071();
  (* rt_role = "connection", rt_spec = "connection_1072", rt_order = 1072, rt_name = "inter-group-16-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1072();
  (* rt_role = "connection", rt_spec = "connection_1073", rt_order = 1073, rt_name = "inter-group-16-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1073();
  (* rt_role = "connection", rt_spec = "connection_1074", rt_order = 1074, rt_name = "inter-group-16-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1074();
  (* rt_role = "connection", rt_spec = "connection_1075", rt_order = 1075, rt_name = "inter-group-16-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1075();
  (* rt_role = "connection", rt_spec = "connection_1076", rt_order = 1076, rt_name = "inter-group-16-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1076();
  (* rt_role = "connection", rt_spec = "connection_1077", rt_order = 1077, rt_name = "inter-group-16-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1077();
  (* rt_role = "connection", rt_spec = "connection_1078", rt_order = 1078, rt_name = "inter-group-16-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1078();
  (* rt_role = "connection", rt_spec = "connection_1079", rt_order = 1079, rt_name = "inter-group-16-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1079();
  (* rt_role = "connection", rt_spec = "connection_1080", rt_order = 1080, rt_name = "inter-group-16-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1080();
  (* rt_role = "connection", rt_spec = "connection_1081", rt_order = 1081, rt_name = "inter-group-16-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1081();
  (* rt_role = "connection", rt_spec = "connection_1082", rt_order = 1082, rt_name = "inter-group-16-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1082();
  (* rt_role = "connection", rt_spec = "connection_1083", rt_order = 1083, rt_name = "inter-group-16-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1083();
  (* rt_role = "connection", rt_spec = "connection_1084", rt_order = 1084, rt_name = "inter-group-16-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1084();
  (* rt_role = "connection", rt_spec = "connection_1085", rt_order = 1085, rt_name = "inter-group-16-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1085();
  (* rt_role = "connection", rt_spec = "connection_1086", rt_order = 1086, rt_name = "inter-group-16-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1086();
  (* rt_role = "connection", rt_spec = "connection_1087", rt_order = 1087, rt_name = "inter-group-16-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1087();
  (* rt_role = "connection", rt_spec = "connection_1088", rt_order = 1088, rt_name = "inter-group-16-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1088();
  (* rt_role = "connection", rt_spec = "connection_1089", rt_order = 1089, rt_name = "inter-group-16-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1089();
  (* rt_role = "connection", rt_spec = "connection_1090", rt_order = 1090, rt_name = "inter-group-16-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1090();
  (* rt_role = "connection", rt_spec = "connection_1091", rt_order = 1091, rt_name = "inter-group-16-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1091();
  (* rt_role = "connection", rt_spec = "connection_1092", rt_order = 1092, rt_name = "inter-group-16-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1092();
  (* rt_role = "connection", rt_spec = "connection_1093", rt_order = 1093, rt_name = "inter-group-16-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1093();
  (* rt_role = "connection", rt_spec = "connection_1094", rt_order = 1094, rt_name = "inter-group-16-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1094();
  (* rt_role = "connection", rt_spec = "connection_1095", rt_order = 1095, rt_name = "inter-group-16-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1095();
  (* rt_role = "connection", rt_spec = "connection_1096", rt_order = 1096, rt_name = "inter-group-16-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1096();
  (* rt_role = "connection", rt_spec = "connection_1097", rt_order = 1097, rt_name = "inter-group-16-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1097();
  (* rt_role = "connection", rt_spec = "connection_1098", rt_order = 1098, rt_name = "inter-group-16-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1098();
  (* rt_role = "connection", rt_spec = "connection_1099", rt_order = 1099, rt_name = "inter-group-16-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1099();
  (* rt_role = "connection", rt_spec = "connection_1100", rt_order = 1100, rt_name = "inter-group-16-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1100();
  (* rt_role = "connection", rt_spec = "connection_1101", rt_order = 1101, rt_name = "inter-group-16-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1101();
  (* rt_role = "connection", rt_spec = "connection_1102", rt_order = 1102, rt_name = "inter-group-16-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1102();
  (* rt_role = "connection", rt_spec = "connection_1103", rt_order = 1103, rt_name = "inter-group-16-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1103();
  (* rt_role = "connection", rt_spec = "connection_1104", rt_order = 1104, rt_name = "inter-group-16-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1104();
  (* rt_role = "connection", rt_spec = "connection_1105", rt_order = 1105, rt_name = "inter-group-16-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1105();
  (* rt_role = "connection", rt_spec = "connection_1106", rt_order = 1106, rt_name = "inter-group-17-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1106();
  (* rt_role = "connection", rt_spec = "connection_1107", rt_order = 1107, rt_name = "inter-group-17-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1107();
  (* rt_role = "connection", rt_spec = "connection_1108", rt_order = 1108, rt_name = "inter-group-17-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1108();
  (* rt_role = "connection", rt_spec = "connection_1109", rt_order = 1109, rt_name = "inter-group-17-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1109();
  (* rt_role = "connection", rt_spec = "connection_1110", rt_order = 1110, rt_name = "inter-group-17-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1110();
  (* rt_role = "connection", rt_spec = "connection_1111", rt_order = 1111, rt_name = "inter-group-17-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1111();
  (* rt_role = "connection", rt_spec = "connection_1112", rt_order = 1112, rt_name = "inter-group-17-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1112();
  (* rt_role = "connection", rt_spec = "connection_1113", rt_order = 1113, rt_name = "inter-group-17-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1113();
  (* rt_role = "connection", rt_spec = "connection_1114", rt_order = 1114, rt_name = "inter-group-17-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1114();
  (* rt_role = "connection", rt_spec = "connection_1115", rt_order = 1115, rt_name = "inter-group-17-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1115();
  (* rt_role = "connection", rt_spec = "connection_1116", rt_order = 1116, rt_name = "inter-group-17-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1116();
  (* rt_role = "connection", rt_spec = "connection_1117", rt_order = 1117, rt_name = "inter-group-17-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1117();
  (* rt_role = "connection", rt_spec = "connection_1118", rt_order = 1118, rt_name = "inter-group-17-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1118();
  (* rt_role = "connection", rt_spec = "connection_1119", rt_order = 1119, rt_name = "inter-group-17-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1119();
  (* rt_role = "connection", rt_spec = "connection_1120", rt_order = 1120, rt_name = "inter-group-17-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1120();
  (* rt_role = "connection", rt_spec = "connection_1121", rt_order = 1121, rt_name = "inter-group-17-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1121();
  (* rt_role = "connection", rt_spec = "connection_1122", rt_order = 1122, rt_name = "inter-group-17-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1122();
  (* rt_role = "connection", rt_spec = "connection_1123", rt_order = 1123, rt_name = "inter-group-17-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1123();
  (* rt_role = "connection", rt_spec = "connection_1124", rt_order = 1124, rt_name = "inter-group-17-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1124();
  (* rt_role = "connection", rt_spec = "connection_1125", rt_order = 1125, rt_name = "inter-group-17-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1125();
  (* rt_role = "connection", rt_spec = "connection_1126", rt_order = 1126, rt_name = "inter-group-17-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1126();
  (* rt_role = "connection", rt_spec = "connection_1127", rt_order = 1127, rt_name = "inter-group-17-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1127();
  (* rt_role = "connection", rt_spec = "connection_1128", rt_order = 1128, rt_name = "inter-group-17-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1128();
  (* rt_role = "connection", rt_spec = "connection_1129", rt_order = 1129, rt_name = "inter-group-17-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1129();
  (* rt_role = "connection", rt_spec = "connection_1130", rt_order = 1130, rt_name = "inter-group-17-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1130();
  (* rt_role = "connection", rt_spec = "connection_1131", rt_order = 1131, rt_name = "inter-group-17-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1131();
  (* rt_role = "connection", rt_spec = "connection_1132", rt_order = 1132, rt_name = "inter-group-17-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1132();
  (* rt_role = "connection", rt_spec = "connection_1133", rt_order = 1133, rt_name = "inter-group-17-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1133();
  (* rt_role = "connection", rt_spec = "connection_1134", rt_order = 1134, rt_name = "inter-group-17-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1134();
  (* rt_role = "connection", rt_spec = "connection_1135", rt_order = 1135, rt_name = "inter-group-17-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1135();
  (* rt_role = "connection", rt_spec = "connection_1136", rt_order = 1136, rt_name = "inter-group-17-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1136();
  (* rt_role = "connection", rt_spec = "connection_1137", rt_order = 1137, rt_name = "inter-group-17-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1137();
  (* rt_role = "connection", rt_spec = "connection_1138", rt_order = 1138, rt_name = "inter-group-17-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1138();
  (* rt_role = "connection", rt_spec = "connection_1139", rt_order = 1139, rt_name = "inter-group-17-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1139();
  (* rt_role = "connection", rt_spec = "connection_1140", rt_order = 1140, rt_name = "inter-group-17-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1140();
  (* rt_role = "connection", rt_spec = "connection_1141", rt_order = 1141, rt_name = "inter-group-17-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1141();
  (* rt_role = "connection", rt_spec = "connection_1142", rt_order = 1142, rt_name = "inter-group-17-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1142();
  (* rt_role = "connection", rt_spec = "connection_1143", rt_order = 1143, rt_name = "inter-group-17-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1143();
  (* rt_role = "connection", rt_spec = "connection_1144", rt_order = 1144, rt_name = "inter-group-17-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1144();
  (* rt_role = "connection", rt_spec = "connection_1145", rt_order = 1145, rt_name = "inter-group-17-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1145();
  (* rt_role = "connection", rt_spec = "connection_1146", rt_order = 1146, rt_name = "inter-group-17-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1146();
  (* rt_role = "connection", rt_spec = "connection_1147", rt_order = 1147, rt_name = "inter-group-17-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1147();
  (* rt_role = "connection", rt_spec = "connection_1148", rt_order = 1148, rt_name = "inter-group-17-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1148();
  (* rt_role = "connection", rt_spec = "connection_1149", rt_order = 1149, rt_name = "inter-group-17-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1149();
  (* rt_role = "connection", rt_spec = "connection_1150", rt_order = 1150, rt_name = "inter-group-17-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1150();
  (* rt_role = "connection", rt_spec = "connection_1151", rt_order = 1151, rt_name = "inter-group-17-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1151();
  (* rt_role = "connection", rt_spec = "connection_1152", rt_order = 1152, rt_name = "inter-group-17-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1152();
  (* rt_role = "connection", rt_spec = "connection_1153", rt_order = 1153, rt_name = "inter-group-17-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1153();
  (* rt_role = "connection", rt_spec = "connection_1154", rt_order = 1154, rt_name = "inter-group-17-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1154();
  (* rt_role = "connection", rt_spec = "connection_1155", rt_order = 1155, rt_name = "inter-group-17-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1155();
  (* rt_role = "connection", rt_spec = "connection_1156", rt_order = 1156, rt_name = "inter-group-17-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1156();
  (* rt_role = "connection", rt_spec = "connection_1157", rt_order = 1157, rt_name = "inter-group-17-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1157();
  (* rt_role = "connection", rt_spec = "connection_1158", rt_order = 1158, rt_name = "inter-group-17-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1158();
  (* rt_role = "connection", rt_spec = "connection_1159", rt_order = 1159, rt_name = "inter-group-17-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1159();
  (* rt_role = "connection", rt_spec = "connection_1160", rt_order = 1160, rt_name = "inter-group-17-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1160();
  (* rt_role = "connection", rt_spec = "connection_1161", rt_order = 1161, rt_name = "inter-group-17-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1161();
  (* rt_role = "connection", rt_spec = "connection_1162", rt_order = 1162, rt_name = "inter-group-18-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1162();
  (* rt_role = "connection", rt_spec = "connection_1163", rt_order = 1163, rt_name = "inter-group-18-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1163();
  (* rt_role = "connection", rt_spec = "connection_1164", rt_order = 1164, rt_name = "inter-group-18-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1164();
  (* rt_role = "connection", rt_spec = "connection_1165", rt_order = 1165, rt_name = "inter-group-18-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1165();
  (* rt_role = "connection", rt_spec = "connection_1166", rt_order = 1166, rt_name = "inter-group-18-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1166();
  (* rt_role = "connection", rt_spec = "connection_1167", rt_order = 1167, rt_name = "inter-group-18-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1167();
  (* rt_role = "connection", rt_spec = "connection_1168", rt_order = 1168, rt_name = "inter-group-18-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1168();
  (* rt_role = "connection", rt_spec = "connection_1169", rt_order = 1169, rt_name = "inter-group-18-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1169();
  (* rt_role = "connection", rt_spec = "connection_1170", rt_order = 1170, rt_name = "inter-group-18-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1170();
  (* rt_role = "connection", rt_spec = "connection_1171", rt_order = 1171, rt_name = "inter-group-18-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1171();
  (* rt_role = "connection", rt_spec = "connection_1172", rt_order = 1172, rt_name = "inter-group-18-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1172();
  (* rt_role = "connection", rt_spec = "connection_1173", rt_order = 1173, rt_name = "inter-group-18-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1173();
  (* rt_role = "connection", rt_spec = "connection_1174", rt_order = 1174, rt_name = "inter-group-18-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1174();
  (* rt_role = "connection", rt_spec = "connection_1175", rt_order = 1175, rt_name = "inter-group-18-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1175();
  (* rt_role = "connection", rt_spec = "connection_1176", rt_order = 1176, rt_name = "inter-group-18-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1176();
  (* rt_role = "connection", rt_spec = "connection_1177", rt_order = 1177, rt_name = "inter-group-18-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1177();
  (* rt_role = "connection", rt_spec = "connection_1178", rt_order = 1178, rt_name = "inter-group-18-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1178();
  (* rt_role = "connection", rt_spec = "connection_1179", rt_order = 1179, rt_name = "inter-group-18-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1179();
  (* rt_role = "connection", rt_spec = "connection_1180", rt_order = 1180, rt_name = "inter-group-18-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1180();
  (* rt_role = "connection", rt_spec = "connection_1181", rt_order = 1181, rt_name = "inter-group-18-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1181();
  (* rt_role = "connection", rt_spec = "connection_1182", rt_order = 1182, rt_name = "inter-group-18-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1182();
  (* rt_role = "connection", rt_spec = "connection_1183", rt_order = 1183, rt_name = "inter-group-18-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1183();
  (* rt_role = "connection", rt_spec = "connection_1184", rt_order = 1184, rt_name = "inter-group-18-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1184();
  (* rt_role = "connection", rt_spec = "connection_1185", rt_order = 1185, rt_name = "inter-group-18-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1185();
  (* rt_role = "connection", rt_spec = "connection_1186", rt_order = 1186, rt_name = "inter-group-18-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1186();
  (* rt_role = "connection", rt_spec = "connection_1187", rt_order = 1187, rt_name = "inter-group-18-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1187();
  (* rt_role = "connection", rt_spec = "connection_1188", rt_order = 1188, rt_name = "inter-group-18-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1188();
  (* rt_role = "connection", rt_spec = "connection_1189", rt_order = 1189, rt_name = "inter-group-18-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1189();
  (* rt_role = "connection", rt_spec = "connection_1190", rt_order = 1190, rt_name = "inter-group-18-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1190();
  (* rt_role = "connection", rt_spec = "connection_1191", rt_order = 1191, rt_name = "inter-group-18-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1191();
  (* rt_role = "connection", rt_spec = "connection_1192", rt_order = 1192, rt_name = "inter-group-18-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1192();
  (* rt_role = "connection", rt_spec = "connection_1193", rt_order = 1193, rt_name = "inter-group-18-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1193();
  (* rt_role = "connection", rt_spec = "connection_1194", rt_order = 1194, rt_name = "inter-group-18-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1194();
  (* rt_role = "connection", rt_spec = "connection_1195", rt_order = 1195, rt_name = "inter-group-18-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1195();
  (* rt_role = "connection", rt_spec = "connection_1196", rt_order = 1196, rt_name = "inter-group-18-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1196();
  (* rt_role = "connection", rt_spec = "connection_1197", rt_order = 1197, rt_name = "inter-group-18-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1197();
  (* rt_role = "connection", rt_spec = "connection_1198", rt_order = 1198, rt_name = "inter-group-18-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1198();
  (* rt_role = "connection", rt_spec = "connection_1199", rt_order = 1199, rt_name = "inter-group-18-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1199();
  (* rt_role = "connection", rt_spec = "connection_1200", rt_order = 1200, rt_name = "inter-group-18-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1200();
  (* rt_role = "connection", rt_spec = "connection_1201", rt_order = 1201, rt_name = "inter-group-18-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1201();
  (* rt_role = "connection", rt_spec = "connection_1202", rt_order = 1202, rt_name = "inter-group-18-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1202();
  (* rt_role = "connection", rt_spec = "connection_1203", rt_order = 1203, rt_name = "inter-group-18-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1203();
  (* rt_role = "connection", rt_spec = "connection_1204", rt_order = 1204, rt_name = "inter-group-18-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1204();
  (* rt_role = "connection", rt_spec = "connection_1205", rt_order = 1205, rt_name = "inter-group-18-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1205();
  (* rt_role = "connection", rt_spec = "connection_1206", rt_order = 1206, rt_name = "inter-group-18-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1206();
  (* rt_role = "connection", rt_spec = "connection_1207", rt_order = 1207, rt_name = "inter-group-18-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1207();
  (* rt_role = "connection", rt_spec = "connection_1208", rt_order = 1208, rt_name = "inter-group-18-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1208();
  (* rt_role = "connection", rt_spec = "connection_1209", rt_order = 1209, rt_name = "inter-group-18-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1209();
  (* rt_role = "connection", rt_spec = "connection_1210", rt_order = 1210, rt_name = "inter-group-18-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1210();
  (* rt_role = "connection", rt_spec = "connection_1211", rt_order = 1211, rt_name = "inter-group-18-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1211();
  (* rt_role = "connection", rt_spec = "connection_1212", rt_order = 1212, rt_name = "inter-group-18-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1212();
  (* rt_role = "connection", rt_spec = "connection_1213", rt_order = 1213, rt_name = "inter-group-18-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1213();
  (* rt_role = "connection", rt_spec = "connection_1214", rt_order = 1214, rt_name = "inter-group-18-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1214();
  (* rt_role = "connection", rt_spec = "connection_1215", rt_order = 1215, rt_name = "inter-group-18-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1215();
  (* rt_role = "connection", rt_spec = "connection_1216", rt_order = 1216, rt_name = "inter-group-18-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1216();
  (* rt_role = "connection", rt_spec = "connection_1217", rt_order = 1217, rt_name = "inter-group-19-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1217();
  (* rt_role = "connection", rt_spec = "connection_1218", rt_order = 1218, rt_name = "inter-group-19-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1218();
  (* rt_role = "connection", rt_spec = "connection_1219", rt_order = 1219, rt_name = "inter-group-19-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1219();
  (* rt_role = "connection", rt_spec = "connection_1220", rt_order = 1220, rt_name = "inter-group-19-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1220();
  (* rt_role = "connection", rt_spec = "connection_1221", rt_order = 1221, rt_name = "inter-group-19-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1221();
  (* rt_role = "connection", rt_spec = "connection_1222", rt_order = 1222, rt_name = "inter-group-19-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1222();
  (* rt_role = "connection", rt_spec = "connection_1223", rt_order = 1223, rt_name = "inter-group-19-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1223();
  (* rt_role = "connection", rt_spec = "connection_1224", rt_order = 1224, rt_name = "inter-group-19-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1224();
  (* rt_role = "connection", rt_spec = "connection_1225", rt_order = 1225, rt_name = "inter-group-19-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1225();
  (* rt_role = "connection", rt_spec = "connection_1226", rt_order = 1226, rt_name = "inter-group-19-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1226();
  (* rt_role = "connection", rt_spec = "connection_1227", rt_order = 1227, rt_name = "inter-group-19-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1227();
  (* rt_role = "connection", rt_spec = "connection_1228", rt_order = 1228, rt_name = "inter-group-19-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1228();
  (* rt_role = "connection", rt_spec = "connection_1229", rt_order = 1229, rt_name = "inter-group-19-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1229();
  (* rt_role = "connection", rt_spec = "connection_1230", rt_order = 1230, rt_name = "inter-group-19-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1230();
  (* rt_role = "connection", rt_spec = "connection_1231", rt_order = 1231, rt_name = "inter-group-19-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1231();
  (* rt_role = "connection", rt_spec = "connection_1232", rt_order = 1232, rt_name = "inter-group-19-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1232();
  (* rt_role = "connection", rt_spec = "connection_1233", rt_order = 1233, rt_name = "inter-group-19-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1233();
  (* rt_role = "connection", rt_spec = "connection_1234", rt_order = 1234, rt_name = "inter-group-19-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1234();
  (* rt_role = "connection", rt_spec = "connection_1235", rt_order = 1235, rt_name = "inter-group-19-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1235();
  (* rt_role = "connection", rt_spec = "connection_1236", rt_order = 1236, rt_name = "inter-group-19-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1236();
  (* rt_role = "connection", rt_spec = "connection_1237", rt_order = 1237, rt_name = "inter-group-19-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1237();
  (* rt_role = "connection", rt_spec = "connection_1238", rt_order = 1238, rt_name = "inter-group-19-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1238();
  (* rt_role = "connection", rt_spec = "connection_1239", rt_order = 1239, rt_name = "inter-group-19-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1239();
  (* rt_role = "connection", rt_spec = "connection_1240", rt_order = 1240, rt_name = "inter-group-19-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1240();
  (* rt_role = "connection", rt_spec = "connection_1241", rt_order = 1241, rt_name = "inter-group-19-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1241();
  (* rt_role = "connection", rt_spec = "connection_1242", rt_order = 1242, rt_name = "inter-group-19-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1242();
  (* rt_role = "connection", rt_spec = "connection_1243", rt_order = 1243, rt_name = "inter-group-19-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1243();
  (* rt_role = "connection", rt_spec = "connection_1244", rt_order = 1244, rt_name = "inter-group-19-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1244();
  (* rt_role = "connection", rt_spec = "connection_1245", rt_order = 1245, rt_name = "inter-group-19-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1245();
  (* rt_role = "connection", rt_spec = "connection_1246", rt_order = 1246, rt_name = "inter-group-19-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1246();
  (* rt_role = "connection", rt_spec = "connection_1247", rt_order = 1247, rt_name = "inter-group-19-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1247();
  (* rt_role = "connection", rt_spec = "connection_1248", rt_order = 1248, rt_name = "inter-group-19-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1248();
  (* rt_role = "connection", rt_spec = "connection_1249", rt_order = 1249, rt_name = "inter-group-19-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1249();
  (* rt_role = "connection", rt_spec = "connection_1250", rt_order = 1250, rt_name = "inter-group-19-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1250();
  (* rt_role = "connection", rt_spec = "connection_1251", rt_order = 1251, rt_name = "inter-group-19-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1251();
  (* rt_role = "connection", rt_spec = "connection_1252", rt_order = 1252, rt_name = "inter-group-19-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1252();
  (* rt_role = "connection", rt_spec = "connection_1253", rt_order = 1253, rt_name = "inter-group-19-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1253();
  (* rt_role = "connection", rt_spec = "connection_1254", rt_order = 1254, rt_name = "inter-group-19-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1254();
  (* rt_role = "connection", rt_spec = "connection_1255", rt_order = 1255, rt_name = "inter-group-19-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1255();
  (* rt_role = "connection", rt_spec = "connection_1256", rt_order = 1256, rt_name = "inter-group-19-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1256();
  (* rt_role = "connection", rt_spec = "connection_1257", rt_order = 1257, rt_name = "inter-group-19-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1257();
  (* rt_role = "connection", rt_spec = "connection_1258", rt_order = 1258, rt_name = "inter-group-19-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1258();
  (* rt_role = "connection", rt_spec = "connection_1259", rt_order = 1259, rt_name = "inter-group-19-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1259();
  (* rt_role = "connection", rt_spec = "connection_1260", rt_order = 1260, rt_name = "inter-group-19-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1260();
  (* rt_role = "connection", rt_spec = "connection_1261", rt_order = 1261, rt_name = "inter-group-19-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1261();
  (* rt_role = "connection", rt_spec = "connection_1262", rt_order = 1262, rt_name = "inter-group-19-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1262();
  (* rt_role = "connection", rt_spec = "connection_1263", rt_order = 1263, rt_name = "inter-group-19-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1263();
  (* rt_role = "connection", rt_spec = "connection_1264", rt_order = 1264, rt_name = "inter-group-19-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1264();
  (* rt_role = "connection", rt_spec = "connection_1265", rt_order = 1265, rt_name = "inter-group-19-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1265();
  (* rt_role = "connection", rt_spec = "connection_1266", rt_order = 1266, rt_name = "inter-group-19-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1266();
  (* rt_role = "connection", rt_spec = "connection_1267", rt_order = 1267, rt_name = "inter-group-19-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1267();
  (* rt_role = "connection", rt_spec = "connection_1268", rt_order = 1268, rt_name = "inter-group-19-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1268();
  (* rt_role = "connection", rt_spec = "connection_1269", rt_order = 1269, rt_name = "inter-group-19-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1269();
  (* rt_role = "connection", rt_spec = "connection_1270", rt_order = 1270, rt_name = "inter-group-19-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1270();
  (* rt_role = "connection", rt_spec = "connection_1271", rt_order = 1271, rt_name = "inter-group-20-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1271();
  (* rt_role = "connection", rt_spec = "connection_1272", rt_order = 1272, rt_name = "inter-group-20-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1272();
  (* rt_role = "connection", rt_spec = "connection_1273", rt_order = 1273, rt_name = "inter-group-20-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1273();
  (* rt_role = "connection", rt_spec = "connection_1274", rt_order = 1274, rt_name = "inter-group-20-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1274();
  (* rt_role = "connection", rt_spec = "connection_1275", rt_order = 1275, rt_name = "inter-group-20-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1275();
  (* rt_role = "connection", rt_spec = "connection_1276", rt_order = 1276, rt_name = "inter-group-20-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1276();
  (* rt_role = "connection", rt_spec = "connection_1277", rt_order = 1277, rt_name = "inter-group-20-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1277();
  (* rt_role = "connection", rt_spec = "connection_1278", rt_order = 1278, rt_name = "inter-group-20-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1278();
  (* rt_role = "connection", rt_spec = "connection_1279", rt_order = 1279, rt_name = "inter-group-20-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1279();
  (* rt_role = "connection", rt_spec = "connection_1280", rt_order = 1280, rt_name = "inter-group-20-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1280();
  (* rt_role = "connection", rt_spec = "connection_1281", rt_order = 1281, rt_name = "inter-group-20-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1281();
  (* rt_role = "connection", rt_spec = "connection_1282", rt_order = 1282, rt_name = "inter-group-20-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1282();
  (* rt_role = "connection", rt_spec = "connection_1283", rt_order = 1283, rt_name = "inter-group-20-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1283();
  (* rt_role = "connection", rt_spec = "connection_1284", rt_order = 1284, rt_name = "inter-group-20-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1284();
  (* rt_role = "connection", rt_spec = "connection_1285", rt_order = 1285, rt_name = "inter-group-20-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1285();
  (* rt_role = "connection", rt_spec = "connection_1286", rt_order = 1286, rt_name = "inter-group-20-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1286();
  (* rt_role = "connection", rt_spec = "connection_1287", rt_order = 1287, rt_name = "inter-group-20-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1287();
  (* rt_role = "connection", rt_spec = "connection_1288", rt_order = 1288, rt_name = "inter-group-20-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1288();
  (* rt_role = "connection", rt_spec = "connection_1289", rt_order = 1289, rt_name = "inter-group-20-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1289();
  (* rt_role = "connection", rt_spec = "connection_1290", rt_order = 1290, rt_name = "inter-group-20-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1290();
  (* rt_role = "connection", rt_spec = "connection_1291", rt_order = 1291, rt_name = "inter-group-20-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1291();
  (* rt_role = "connection", rt_spec = "connection_1292", rt_order = 1292, rt_name = "inter-group-20-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1292();
  (* rt_role = "connection", rt_spec = "connection_1293", rt_order = 1293, rt_name = "inter-group-20-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1293();
  (* rt_role = "connection", rt_spec = "connection_1294", rt_order = 1294, rt_name = "inter-group-20-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1294();
  (* rt_role = "connection", rt_spec = "connection_1295", rt_order = 1295, rt_name = "inter-group-20-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1295();
  (* rt_role = "connection", rt_spec = "connection_1296", rt_order = 1296, rt_name = "inter-group-20-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1296();
  (* rt_role = "connection", rt_spec = "connection_1297", rt_order = 1297, rt_name = "inter-group-20-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1297();
  (* rt_role = "connection", rt_spec = "connection_1298", rt_order = 1298, rt_name = "inter-group-20-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1298();
  (* rt_role = "connection", rt_spec = "connection_1299", rt_order = 1299, rt_name = "inter-group-20-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1299();
  (* rt_role = "connection", rt_spec = "connection_1300", rt_order = 1300, rt_name = "inter-group-20-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1300();
  (* rt_role = "connection", rt_spec = "connection_1301", rt_order = 1301, rt_name = "inter-group-20-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1301();
  (* rt_role = "connection", rt_spec = "connection_1302", rt_order = 1302, rt_name = "inter-group-20-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1302();
  (* rt_role = "connection", rt_spec = "connection_1303", rt_order = 1303, rt_name = "inter-group-20-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1303();
  (* rt_role = "connection", rt_spec = "connection_1304", rt_order = 1304, rt_name = "inter-group-20-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1304();
  (* rt_role = "connection", rt_spec = "connection_1305", rt_order = 1305, rt_name = "inter-group-20-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1305();
  (* rt_role = "connection", rt_spec = "connection_1306", rt_order = 1306, rt_name = "inter-group-20-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1306();
  (* rt_role = "connection", rt_spec = "connection_1307", rt_order = 1307, rt_name = "inter-group-20-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1307();
  (* rt_role = "connection", rt_spec = "connection_1308", rt_order = 1308, rt_name = "inter-group-20-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1308();
  (* rt_role = "connection", rt_spec = "connection_1309", rt_order = 1309, rt_name = "inter-group-20-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1309();
  (* rt_role = "connection", rt_spec = "connection_1310", rt_order = 1310, rt_name = "inter-group-20-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1310();
  (* rt_role = "connection", rt_spec = "connection_1311", rt_order = 1311, rt_name = "inter-group-20-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1311();
  (* rt_role = "connection", rt_spec = "connection_1312", rt_order = 1312, rt_name = "inter-group-20-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1312();
  (* rt_role = "connection", rt_spec = "connection_1313", rt_order = 1313, rt_name = "inter-group-20-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1313();
  (* rt_role = "connection", rt_spec = "connection_1314", rt_order = 1314, rt_name = "inter-group-20-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1314();
  (* rt_role = "connection", rt_spec = "connection_1315", rt_order = 1315, rt_name = "inter-group-20-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1315();
  (* rt_role = "connection", rt_spec = "connection_1316", rt_order = 1316, rt_name = "inter-group-20-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1316();
  (* rt_role = "connection", rt_spec = "connection_1317", rt_order = 1317, rt_name = "inter-group-20-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1317();
  (* rt_role = "connection", rt_spec = "connection_1318", rt_order = 1318, rt_name = "inter-group-20-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1318();
  (* rt_role = "connection", rt_spec = "connection_1319", rt_order = 1319, rt_name = "inter-group-20-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1319();
  (* rt_role = "connection", rt_spec = "connection_1320", rt_order = 1320, rt_name = "inter-group-20-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1320();
  (* rt_role = "connection", rt_spec = "connection_1321", rt_order = 1321, rt_name = "inter-group-20-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1321();
  (* rt_role = "connection", rt_spec = "connection_1322", rt_order = 1322, rt_name = "inter-group-20-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1322();
  (* rt_role = "connection", rt_spec = "connection_1323", rt_order = 1323, rt_name = "inter-group-20-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1323();
  (* rt_role = "connection", rt_spec = "connection_1324", rt_order = 1324, rt_name = "inter-group-21-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1324();
  (* rt_role = "connection", rt_spec = "connection_1325", rt_order = 1325, rt_name = "inter-group-21-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1325();
  (* rt_role = "connection", rt_spec = "connection_1326", rt_order = 1326, rt_name = "inter-group-21-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1326();
  (* rt_role = "connection", rt_spec = "connection_1327", rt_order = 1327, rt_name = "inter-group-21-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1327();
  (* rt_role = "connection", rt_spec = "connection_1328", rt_order = 1328, rt_name = "inter-group-21-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1328();
  (* rt_role = "connection", rt_spec = "connection_1329", rt_order = 1329, rt_name = "inter-group-21-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1329();
  (* rt_role = "connection", rt_spec = "connection_1330", rt_order = 1330, rt_name = "inter-group-21-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1330();
  (* rt_role = "connection", rt_spec = "connection_1331", rt_order = 1331, rt_name = "inter-group-21-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1331();
  (* rt_role = "connection", rt_spec = "connection_1332", rt_order = 1332, rt_name = "inter-group-21-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1332();
  (* rt_role = "connection", rt_spec = "connection_1333", rt_order = 1333, rt_name = "inter-group-21-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1333();
  (* rt_role = "connection", rt_spec = "connection_1334", rt_order = 1334, rt_name = "inter-group-21-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1334();
  (* rt_role = "connection", rt_spec = "connection_1335", rt_order = 1335, rt_name = "inter-group-21-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1335();
  (* rt_role = "connection", rt_spec = "connection_1336", rt_order = 1336, rt_name = "inter-group-21-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1336();
  (* rt_role = "connection", rt_spec = "connection_1337", rt_order = 1337, rt_name = "inter-group-21-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1337();
  (* rt_role = "connection", rt_spec = "connection_1338", rt_order = 1338, rt_name = "inter-group-21-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1338();
  (* rt_role = "connection", rt_spec = "connection_1339", rt_order = 1339, rt_name = "inter-group-21-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1339();
  (* rt_role = "connection", rt_spec = "connection_1340", rt_order = 1340, rt_name = "inter-group-21-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1340();
  (* rt_role = "connection", rt_spec = "connection_1341", rt_order = 1341, rt_name = "inter-group-21-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1341();
  (* rt_role = "connection", rt_spec = "connection_1342", rt_order = 1342, rt_name = "inter-group-21-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1342();
  (* rt_role = "connection", rt_spec = "connection_1343", rt_order = 1343, rt_name = "inter-group-21-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1343();
  (* rt_role = "connection", rt_spec = "connection_1344", rt_order = 1344, rt_name = "inter-group-21-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1344();
  (* rt_role = "connection", rt_spec = "connection_1345", rt_order = 1345, rt_name = "inter-group-21-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1345();
  (* rt_role = "connection", rt_spec = "connection_1346", rt_order = 1346, rt_name = "inter-group-21-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1346();
  (* rt_role = "connection", rt_spec = "connection_1347", rt_order = 1347, rt_name = "inter-group-21-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1347();
  (* rt_role = "connection", rt_spec = "connection_1348", rt_order = 1348, rt_name = "inter-group-21-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1348();
  (* rt_role = "connection", rt_spec = "connection_1349", rt_order = 1349, rt_name = "inter-group-21-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1349();
  (* rt_role = "connection", rt_spec = "connection_1350", rt_order = 1350, rt_name = "inter-group-21-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1350();
  (* rt_role = "connection", rt_spec = "connection_1351", rt_order = 1351, rt_name = "inter-group-21-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1351();
  (* rt_role = "connection", rt_spec = "connection_1352", rt_order = 1352, rt_name = "inter-group-21-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1352();
  (* rt_role = "connection", rt_spec = "connection_1353", rt_order = 1353, rt_name = "inter-group-21-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1353();
  (* rt_role = "connection", rt_spec = "connection_1354", rt_order = 1354, rt_name = "inter-group-21-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1354();
  (* rt_role = "connection", rt_spec = "connection_1355", rt_order = 1355, rt_name = "inter-group-21-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1355();
  (* rt_role = "connection", rt_spec = "connection_1356", rt_order = 1356, rt_name = "inter-group-21-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1356();
  (* rt_role = "connection", rt_spec = "connection_1357", rt_order = 1357, rt_name = "inter-group-21-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1357();
  (* rt_role = "connection", rt_spec = "connection_1358", rt_order = 1358, rt_name = "inter-group-21-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1358();
  (* rt_role = "connection", rt_spec = "connection_1359", rt_order = 1359, rt_name = "inter-group-21-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1359();
  (* rt_role = "connection", rt_spec = "connection_1360", rt_order = 1360, rt_name = "inter-group-21-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1360();
  (* rt_role = "connection", rt_spec = "connection_1361", rt_order = 1361, rt_name = "inter-group-21-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1361();
  (* rt_role = "connection", rt_spec = "connection_1362", rt_order = 1362, rt_name = "inter-group-21-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1362();
  (* rt_role = "connection", rt_spec = "connection_1363", rt_order = 1363, rt_name = "inter-group-21-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1363();
  (* rt_role = "connection", rt_spec = "connection_1364", rt_order = 1364, rt_name = "inter-group-21-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1364();
  (* rt_role = "connection", rt_spec = "connection_1365", rt_order = 1365, rt_name = "inter-group-21-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1365();
  (* rt_role = "connection", rt_spec = "connection_1366", rt_order = 1366, rt_name = "inter-group-21-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1366();
  (* rt_role = "connection", rt_spec = "connection_1367", rt_order = 1367, rt_name = "inter-group-21-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1367();
  (* rt_role = "connection", rt_spec = "connection_1368", rt_order = 1368, rt_name = "inter-group-21-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1368();
  (* rt_role = "connection", rt_spec = "connection_1369", rt_order = 1369, rt_name = "inter-group-21-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1369();
  (* rt_role = "connection", rt_spec = "connection_1370", rt_order = 1370, rt_name = "inter-group-21-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1370();
  (* rt_role = "connection", rt_spec = "connection_1371", rt_order = 1371, rt_name = "inter-group-21-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1371();
  (* rt_role = "connection", rt_spec = "connection_1372", rt_order = 1372, rt_name = "inter-group-21-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1372();
  (* rt_role = "connection", rt_spec = "connection_1373", rt_order = 1373, rt_name = "inter-group-21-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1373();
  (* rt_role = "connection", rt_spec = "connection_1374", rt_order = 1374, rt_name = "inter-group-21-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1374();
  (* rt_role = "connection", rt_spec = "connection_1375", rt_order = 1375, rt_name = "inter-group-21-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1375();
  (* rt_role = "connection", rt_spec = "connection_1376", rt_order = 1376, rt_name = "inter-group-22-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1376();
  (* rt_role = "connection", rt_spec = "connection_1377", rt_order = 1377, rt_name = "inter-group-22-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1377();
  (* rt_role = "connection", rt_spec = "connection_1378", rt_order = 1378, rt_name = "inter-group-22-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1378();
  (* rt_role = "connection", rt_spec = "connection_1379", rt_order = 1379, rt_name = "inter-group-22-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1379();
  (* rt_role = "connection", rt_spec = "connection_1380", rt_order = 1380, rt_name = "inter-group-22-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1380();
  (* rt_role = "connection", rt_spec = "connection_1381", rt_order = 1381, rt_name = "inter-group-22-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1381();
  (* rt_role = "connection", rt_spec = "connection_1382", rt_order = 1382, rt_name = "inter-group-22-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1382();
  (* rt_role = "connection", rt_spec = "connection_1383", rt_order = 1383, rt_name = "inter-group-22-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1383();
  (* rt_role = "connection", rt_spec = "connection_1384", rt_order = 1384, rt_name = "inter-group-22-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1384();
  (* rt_role = "connection", rt_spec = "connection_1385", rt_order = 1385, rt_name = "inter-group-22-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1385();
  (* rt_role = "connection", rt_spec = "connection_1386", rt_order = 1386, rt_name = "inter-group-22-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1386();
  (* rt_role = "connection", rt_spec = "connection_1387", rt_order = 1387, rt_name = "inter-group-22-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1387();
  (* rt_role = "connection", rt_spec = "connection_1388", rt_order = 1388, rt_name = "inter-group-22-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1388();
  (* rt_role = "connection", rt_spec = "connection_1389", rt_order = 1389, rt_name = "inter-group-22-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1389();
  (* rt_role = "connection", rt_spec = "connection_1390", rt_order = 1390, rt_name = "inter-group-22-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1390();
  (* rt_role = "connection", rt_spec = "connection_1391", rt_order = 1391, rt_name = "inter-group-22-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1391();
  (* rt_role = "connection", rt_spec = "connection_1392", rt_order = 1392, rt_name = "inter-group-22-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1392();
  (* rt_role = "connection", rt_spec = "connection_1393", rt_order = 1393, rt_name = "inter-group-22-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1393();
  (* rt_role = "connection", rt_spec = "connection_1394", rt_order = 1394, rt_name = "inter-group-22-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1394();
  (* rt_role = "connection", rt_spec = "connection_1395", rt_order = 1395, rt_name = "inter-group-22-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1395();
  (* rt_role = "connection", rt_spec = "connection_1396", rt_order = 1396, rt_name = "inter-group-22-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1396();
  (* rt_role = "connection", rt_spec = "connection_1397", rt_order = 1397, rt_name = "inter-group-22-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1397();
  (* rt_role = "connection", rt_spec = "connection_1398", rt_order = 1398, rt_name = "inter-group-22-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1398();
  (* rt_role = "connection", rt_spec = "connection_1399", rt_order = 1399, rt_name = "inter-group-22-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1399();
  (* rt_role = "connection", rt_spec = "connection_1400", rt_order = 1400, rt_name = "inter-group-22-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1400();
  (* rt_role = "connection", rt_spec = "connection_1401", rt_order = 1401, rt_name = "inter-group-22-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1401();
  (* rt_role = "connection", rt_spec = "connection_1402", rt_order = 1402, rt_name = "inter-group-22-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1402();
  (* rt_role = "connection", rt_spec = "connection_1403", rt_order = 1403, rt_name = "inter-group-22-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1403();
  (* rt_role = "connection", rt_spec = "connection_1404", rt_order = 1404, rt_name = "inter-group-22-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1404();
  (* rt_role = "connection", rt_spec = "connection_1405", rt_order = 1405, rt_name = "inter-group-22-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1405();
  (* rt_role = "connection", rt_spec = "connection_1406", rt_order = 1406, rt_name = "inter-group-22-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1406();
  (* rt_role = "connection", rt_spec = "connection_1407", rt_order = 1407, rt_name = "inter-group-22-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1407();
  (* rt_role = "connection", rt_spec = "connection_1408", rt_order = 1408, rt_name = "inter-group-22-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1408();
  (* rt_role = "connection", rt_spec = "connection_1409", rt_order = 1409, rt_name = "inter-group-22-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1409();
  (* rt_role = "connection", rt_spec = "connection_1410", rt_order = 1410, rt_name = "inter-group-22-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1410();
  (* rt_role = "connection", rt_spec = "connection_1411", rt_order = 1411, rt_name = "inter-group-22-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1411();
  (* rt_role = "connection", rt_spec = "connection_1412", rt_order = 1412, rt_name = "inter-group-22-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1412();
  (* rt_role = "connection", rt_spec = "connection_1413", rt_order = 1413, rt_name = "inter-group-22-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1413();
  (* rt_role = "connection", rt_spec = "connection_1414", rt_order = 1414, rt_name = "inter-group-22-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1414();
  (* rt_role = "connection", rt_spec = "connection_1415", rt_order = 1415, rt_name = "inter-group-22-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1415();
  (* rt_role = "connection", rt_spec = "connection_1416", rt_order = 1416, rt_name = "inter-group-22-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1416();
  (* rt_role = "connection", rt_spec = "connection_1417", rt_order = 1417, rt_name = "inter-group-22-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1417();
  (* rt_role = "connection", rt_spec = "connection_1418", rt_order = 1418, rt_name = "inter-group-22-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1418();
  (* rt_role = "connection", rt_spec = "connection_1419", rt_order = 1419, rt_name = "inter-group-22-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1419();
  (* rt_role = "connection", rt_spec = "connection_1420", rt_order = 1420, rt_name = "inter-group-22-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1420();
  (* rt_role = "connection", rt_spec = "connection_1421", rt_order = 1421, rt_name = "inter-group-22-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1421();
  (* rt_role = "connection", rt_spec = "connection_1422", rt_order = 1422, rt_name = "inter-group-22-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1422();
  (* rt_role = "connection", rt_spec = "connection_1423", rt_order = 1423, rt_name = "inter-group-22-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1423();
  (* rt_role = "connection", rt_spec = "connection_1424", rt_order = 1424, rt_name = "inter-group-22-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1424();
  (* rt_role = "connection", rt_spec = "connection_1425", rt_order = 1425, rt_name = "inter-group-22-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1425();
  (* rt_role = "connection", rt_spec = "connection_1426", rt_order = 1426, rt_name = "inter-group-22-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1426();
  (* rt_role = "connection", rt_spec = "connection_1427", rt_order = 1427, rt_name = "inter-group-23-24", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1427();
  (* rt_role = "connection", rt_spec = "connection_1428", rt_order = 1428, rt_name = "inter-group-23-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1428();
  (* rt_role = "connection", rt_spec = "connection_1429", rt_order = 1429, rt_name = "inter-group-23-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1429();
  (* rt_role = "connection", rt_spec = "connection_1430", rt_order = 1430, rt_name = "inter-group-23-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1430();
  (* rt_role = "connection", rt_spec = "connection_1431", rt_order = 1431, rt_name = "inter-group-23-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1431();
  (* rt_role = "connection", rt_spec = "connection_1432", rt_order = 1432, rt_name = "inter-group-23-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1432();
  (* rt_role = "connection", rt_spec = "connection_1433", rt_order = 1433, rt_name = "inter-group-23-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1433();
  (* rt_role = "connection", rt_spec = "connection_1434", rt_order = 1434, rt_name = "inter-group-23-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1434();
  (* rt_role = "connection", rt_spec = "connection_1435", rt_order = 1435, rt_name = "inter-group-23-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1435();
  (* rt_role = "connection", rt_spec = "connection_1436", rt_order = 1436, rt_name = "inter-group-23-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1436();
  (* rt_role = "connection", rt_spec = "connection_1437", rt_order = 1437, rt_name = "inter-group-23-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1437();
  (* rt_role = "connection", rt_spec = "connection_1438", rt_order = 1438, rt_name = "inter-group-23-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1438();
  (* rt_role = "connection", rt_spec = "connection_1439", rt_order = 1439, rt_name = "inter-group-23-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1439();
  (* rt_role = "connection", rt_spec = "connection_1440", rt_order = 1440, rt_name = "inter-group-23-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1440();
  (* rt_role = "connection", rt_spec = "connection_1441", rt_order = 1441, rt_name = "inter-group-23-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1441();
  (* rt_role = "connection", rt_spec = "connection_1442", rt_order = 1442, rt_name = "inter-group-23-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1442();
  (* rt_role = "connection", rt_spec = "connection_1443", rt_order = 1443, rt_name = "inter-group-23-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1443();
  (* rt_role = "connection", rt_spec = "connection_1444", rt_order = 1444, rt_name = "inter-group-23-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1444();
  (* rt_role = "connection", rt_spec = "connection_1445", rt_order = 1445, rt_name = "inter-group-23-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1445();
  (* rt_role = "connection", rt_spec = "connection_1446", rt_order = 1446, rt_name = "inter-group-23-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1446();
  (* rt_role = "connection", rt_spec = "connection_1447", rt_order = 1447, rt_name = "inter-group-23-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1447();
  (* rt_role = "connection", rt_spec = "connection_1448", rt_order = 1448, rt_name = "inter-group-23-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1448();
  (* rt_role = "connection", rt_spec = "connection_1449", rt_order = 1449, rt_name = "inter-group-23-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1449();
  (* rt_role = "connection", rt_spec = "connection_1450", rt_order = 1450, rt_name = "inter-group-23-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1450();
  (* rt_role = "connection", rt_spec = "connection_1451", rt_order = 1451, rt_name = "inter-group-23-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1451();
  (* rt_role = "connection", rt_spec = "connection_1452", rt_order = 1452, rt_name = "inter-group-23-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1452();
  (* rt_role = "connection", rt_spec = "connection_1453", rt_order = 1453, rt_name = "inter-group-23-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1453();
  (* rt_role = "connection", rt_spec = "connection_1454", rt_order = 1454, rt_name = "inter-group-23-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1454();
  (* rt_role = "connection", rt_spec = "connection_1455", rt_order = 1455, rt_name = "inter-group-23-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1455();
  (* rt_role = "connection", rt_spec = "connection_1456", rt_order = 1456, rt_name = "inter-group-23-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1456();
  (* rt_role = "connection", rt_spec = "connection_1457", rt_order = 1457, rt_name = "inter-group-23-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1457();
  (* rt_role = "connection", rt_spec = "connection_1458", rt_order = 1458, rt_name = "inter-group-23-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1458();
  (* rt_role = "connection", rt_spec = "connection_1459", rt_order = 1459, rt_name = "inter-group-23-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1459();
  (* rt_role = "connection", rt_spec = "connection_1460", rt_order = 1460, rt_name = "inter-group-23-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1460();
  (* rt_role = "connection", rt_spec = "connection_1461", rt_order = 1461, rt_name = "inter-group-23-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1461();
  (* rt_role = "connection", rt_spec = "connection_1462", rt_order = 1462, rt_name = "inter-group-23-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1462();
  (* rt_role = "connection", rt_spec = "connection_1463", rt_order = 1463, rt_name = "inter-group-23-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1463();
  (* rt_role = "connection", rt_spec = "connection_1464", rt_order = 1464, rt_name = "inter-group-23-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1464();
  (* rt_role = "connection", rt_spec = "connection_1465", rt_order = 1465, rt_name = "inter-group-23-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1465();
  (* rt_role = "connection", rt_spec = "connection_1466", rt_order = 1466, rt_name = "inter-group-23-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1466();
  (* rt_role = "connection", rt_spec = "connection_1467", rt_order = 1467, rt_name = "inter-group-23-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1467();
  (* rt_role = "connection", rt_spec = "connection_1468", rt_order = 1468, rt_name = "inter-group-23-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1468();
  (* rt_role = "connection", rt_spec = "connection_1469", rt_order = 1469, rt_name = "inter-group-23-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1469();
  (* rt_role = "connection", rt_spec = "connection_1470", rt_order = 1470, rt_name = "inter-group-23-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1470();
  (* rt_role = "connection", rt_spec = "connection_1471", rt_order = 1471, rt_name = "inter-group-23-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1471();
  (* rt_role = "connection", rt_spec = "connection_1472", rt_order = 1472, rt_name = "inter-group-23-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1472();
  (* rt_role = "connection", rt_spec = "connection_1473", rt_order = 1473, rt_name = "inter-group-23-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1473();
  (* rt_role = "connection", rt_spec = "connection_1474", rt_order = 1474, rt_name = "inter-group-23-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1474();
  (* rt_role = "connection", rt_spec = "connection_1475", rt_order = 1475, rt_name = "inter-group-23-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1475();
  (* rt_role = "connection", rt_spec = "connection_1476", rt_order = 1476, rt_name = "inter-group-23-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1476();
  (* rt_role = "connection", rt_spec = "connection_1477", rt_order = 1477, rt_name = "inter-group-24-25", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1477();
  (* rt_role = "connection", rt_spec = "connection_1478", rt_order = 1478, rt_name = "inter-group-24-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1478();
  (* rt_role = "connection", rt_spec = "connection_1479", rt_order = 1479, rt_name = "inter-group-24-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1479();
  (* rt_role = "connection", rt_spec = "connection_1480", rt_order = 1480, rt_name = "inter-group-24-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1480();
  (* rt_role = "connection", rt_spec = "connection_1481", rt_order = 1481, rt_name = "inter-group-24-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1481();
  (* rt_role = "connection", rt_spec = "connection_1482", rt_order = 1482, rt_name = "inter-group-24-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1482();
  (* rt_role = "connection", rt_spec = "connection_1483", rt_order = 1483, rt_name = "inter-group-24-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1483();
  (* rt_role = "connection", rt_spec = "connection_1484", rt_order = 1484, rt_name = "inter-group-24-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1484();
  (* rt_role = "connection", rt_spec = "connection_1485", rt_order = 1485, rt_name = "inter-group-24-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1485();
  (* rt_role = "connection", rt_spec = "connection_1486", rt_order = 1486, rt_name = "inter-group-24-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1486();
  (* rt_role = "connection", rt_spec = "connection_1487", rt_order = 1487, rt_name = "inter-group-24-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1487();
  (* rt_role = "connection", rt_spec = "connection_1488", rt_order = 1488, rt_name = "inter-group-24-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1488();
  (* rt_role = "connection", rt_spec = "connection_1489", rt_order = 1489, rt_name = "inter-group-24-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1489();
  (* rt_role = "connection", rt_spec = "connection_1490", rt_order = 1490, rt_name = "inter-group-24-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1490();
  (* rt_role = "connection", rt_spec = "connection_1491", rt_order = 1491, rt_name = "inter-group-24-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1491();
  (* rt_role = "connection", rt_spec = "connection_1492", rt_order = 1492, rt_name = "inter-group-24-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1492();
  (* rt_role = "connection", rt_spec = "connection_1493", rt_order = 1493, rt_name = "inter-group-24-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1493();
  (* rt_role = "connection", rt_spec = "connection_1494", rt_order = 1494, rt_name = "inter-group-24-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1494();
  (* rt_role = "connection", rt_spec = "connection_1495", rt_order = 1495, rt_name = "inter-group-24-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1495();
  (* rt_role = "connection", rt_spec = "connection_1496", rt_order = 1496, rt_name = "inter-group-24-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1496();
  (* rt_role = "connection", rt_spec = "connection_1497", rt_order = 1497, rt_name = "inter-group-24-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1497();
  (* rt_role = "connection", rt_spec = "connection_1498", rt_order = 1498, rt_name = "inter-group-24-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1498();
  (* rt_role = "connection", rt_spec = "connection_1499", rt_order = 1499, rt_name = "inter-group-24-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1499();
  (* rt_role = "connection", rt_spec = "connection_1500", rt_order = 1500, rt_name = "inter-group-24-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1500();
  (* rt_role = "connection", rt_spec = "connection_1501", rt_order = 1501, rt_name = "inter-group-24-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1501();
  (* rt_role = "connection", rt_spec = "connection_1502", rt_order = 1502, rt_name = "inter-group-24-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1502();
  (* rt_role = "connection", rt_spec = "connection_1503", rt_order = 1503, rt_name = "inter-group-24-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1503();
  (* rt_role = "connection", rt_spec = "connection_1504", rt_order = 1504, rt_name = "inter-group-24-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1504();
  (* rt_role = "connection", rt_spec = "connection_1505", rt_order = 1505, rt_name = "inter-group-24-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1505();
  (* rt_role = "connection", rt_spec = "connection_1506", rt_order = 1506, rt_name = "inter-group-24-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1506();
  (* rt_role = "connection", rt_spec = "connection_1507", rt_order = 1507, rt_name = "inter-group-24-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1507();
  (* rt_role = "connection", rt_spec = "connection_1508", rt_order = 1508, rt_name = "inter-group-24-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1508();
  (* rt_role = "connection", rt_spec = "connection_1509", rt_order = 1509, rt_name = "inter-group-24-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1509();
  (* rt_role = "connection", rt_spec = "connection_1510", rt_order = 1510, rt_name = "inter-group-24-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1510();
  (* rt_role = "connection", rt_spec = "connection_1511", rt_order = 1511, rt_name = "inter-group-24-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1511();
  (* rt_role = "connection", rt_spec = "connection_1512", rt_order = 1512, rt_name = "inter-group-24-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1512();
  (* rt_role = "connection", rt_spec = "connection_1513", rt_order = 1513, rt_name = "inter-group-24-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1513();
  (* rt_role = "connection", rt_spec = "connection_1514", rt_order = 1514, rt_name = "inter-group-24-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1514();
  (* rt_role = "connection", rt_spec = "connection_1515", rt_order = 1515, rt_name = "inter-group-24-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1515();
  (* rt_role = "connection", rt_spec = "connection_1516", rt_order = 1516, rt_name = "inter-group-24-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1516();
  (* rt_role = "connection", rt_spec = "connection_1517", rt_order = 1517, rt_name = "inter-group-24-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1517();
  (* rt_role = "connection", rt_spec = "connection_1518", rt_order = 1518, rt_name = "inter-group-24-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1518();
  (* rt_role = "connection", rt_spec = "connection_1519", rt_order = 1519, rt_name = "inter-group-24-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1519();
  (* rt_role = "connection", rt_spec = "connection_1520", rt_order = 1520, rt_name = "inter-group-24-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1520();
  (* rt_role = "connection", rt_spec = "connection_1521", rt_order = 1521, rt_name = "inter-group-24-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1521();
  (* rt_role = "connection", rt_spec = "connection_1522", rt_order = 1522, rt_name = "inter-group-24-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1522();
  (* rt_role = "connection", rt_spec = "connection_1523", rt_order = 1523, rt_name = "inter-group-24-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1523();
  (* rt_role = "connection", rt_spec = "connection_1524", rt_order = 1524, rt_name = "inter-group-24-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1524();
  (* rt_role = "connection", rt_spec = "connection_1525", rt_order = 1525, rt_name = "inter-group-24-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_24/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1525();
  (* rt_role = "connection", rt_spec = "connection_1526", rt_order = 1526, rt_name = "inter-group-25-26", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1526();
  (* rt_role = "connection", rt_spec = "connection_1527", rt_order = 1527, rt_name = "inter-group-25-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1527();
  (* rt_role = "connection", rt_spec = "connection_1528", rt_order = 1528, rt_name = "inter-group-25-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1528();
  (* rt_role = "connection", rt_spec = "connection_1529", rt_order = 1529, rt_name = "inter-group-25-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1529();
  (* rt_role = "connection", rt_spec = "connection_1530", rt_order = 1530, rt_name = "inter-group-25-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1530();
  (* rt_role = "connection", rt_spec = "connection_1531", rt_order = 1531, rt_name = "inter-group-25-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1531();
  (* rt_role = "connection", rt_spec = "connection_1532", rt_order = 1532, rt_name = "inter-group-25-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1532();
  (* rt_role = "connection", rt_spec = "connection_1533", rt_order = 1533, rt_name = "inter-group-25-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1533();
  (* rt_role = "connection", rt_spec = "connection_1534", rt_order = 1534, rt_name = "inter-group-25-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1534();
  (* rt_role = "connection", rt_spec = "connection_1535", rt_order = 1535, rt_name = "inter-group-25-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1535();
  (* rt_role = "connection", rt_spec = "connection_1536", rt_order = 1536, rt_name = "inter-group-25-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1536();
  (* rt_role = "connection", rt_spec = "connection_1537", rt_order = 1537, rt_name = "inter-group-25-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1537();
  (* rt_role = "connection", rt_spec = "connection_1538", rt_order = 1538, rt_name = "inter-group-25-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1538();
  (* rt_role = "connection", rt_spec = "connection_1539", rt_order = 1539, rt_name = "inter-group-25-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1539();
  (* rt_role = "connection", rt_spec = "connection_1540", rt_order = 1540, rt_name = "inter-group-25-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1540();
  (* rt_role = "connection", rt_spec = "connection_1541", rt_order = 1541, rt_name = "inter-group-25-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1541();
  (* rt_role = "connection", rt_spec = "connection_1542", rt_order = 1542, rt_name = "inter-group-25-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1542();
  (* rt_role = "connection", rt_spec = "connection_1543", rt_order = 1543, rt_name = "inter-group-25-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1543();
  (* rt_role = "connection", rt_spec = "connection_1544", rt_order = 1544, rt_name = "inter-group-25-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1544();
  (* rt_role = "connection", rt_spec = "connection_1545", rt_order = 1545, rt_name = "inter-group-25-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1545();
  (* rt_role = "connection", rt_spec = "connection_1546", rt_order = 1546, rt_name = "inter-group-25-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1546();
  (* rt_role = "connection", rt_spec = "connection_1547", rt_order = 1547, rt_name = "inter-group-25-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1547();
  (* rt_role = "connection", rt_spec = "connection_1548", rt_order = 1548, rt_name = "inter-group-25-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1548();
  (* rt_role = "connection", rt_spec = "connection_1549", rt_order = 1549, rt_name = "inter-group-25-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1549();
  (* rt_role = "connection", rt_spec = "connection_1550", rt_order = 1550, rt_name = "inter-group-25-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1550();
  (* rt_role = "connection", rt_spec = "connection_1551", rt_order = 1551, rt_name = "inter-group-25-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1551();
  (* rt_role = "connection", rt_spec = "connection_1552", rt_order = 1552, rt_name = "inter-group-25-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1552();
  (* rt_role = "connection", rt_spec = "connection_1553", rt_order = 1553, rt_name = "inter-group-25-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1553();
  (* rt_role = "connection", rt_spec = "connection_1554", rt_order = 1554, rt_name = "inter-group-25-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1554();
  (* rt_role = "connection", rt_spec = "connection_1555", rt_order = 1555, rt_name = "inter-group-25-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1555();
  (* rt_role = "connection", rt_spec = "connection_1556", rt_order = 1556, rt_name = "inter-group-25-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1556();
  (* rt_role = "connection", rt_spec = "connection_1557", rt_order = 1557, rt_name = "inter-group-25-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1557();
  (* rt_role = "connection", rt_spec = "connection_1558", rt_order = 1558, rt_name = "inter-group-25-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1558();
  (* rt_role = "connection", rt_spec = "connection_1559", rt_order = 1559, rt_name = "inter-group-25-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1559();
  (* rt_role = "connection", rt_spec = "connection_1560", rt_order = 1560, rt_name = "inter-group-25-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1560();
  (* rt_role = "connection", rt_spec = "connection_1561", rt_order = 1561, rt_name = "inter-group-25-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1561();
  (* rt_role = "connection", rt_spec = "connection_1562", rt_order = 1562, rt_name = "inter-group-25-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1562();
  (* rt_role = "connection", rt_spec = "connection_1563", rt_order = 1563, rt_name = "inter-group-25-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1563();
  (* rt_role = "connection", rt_spec = "connection_1564", rt_order = 1564, rt_name = "inter-group-25-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1564();
  (* rt_role = "connection", rt_spec = "connection_1565", rt_order = 1565, rt_name = "inter-group-25-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1565();
  (* rt_role = "connection", rt_spec = "connection_1566", rt_order = 1566, rt_name = "inter-group-25-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1566();
  (* rt_role = "connection", rt_spec = "connection_1567", rt_order = 1567, rt_name = "inter-group-25-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1567();
  (* rt_role = "connection", rt_spec = "connection_1568", rt_order = 1568, rt_name = "inter-group-25-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1568();
  (* rt_role = "connection", rt_spec = "connection_1569", rt_order = 1569, rt_name = "inter-group-25-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1569();
  (* rt_role = "connection", rt_spec = "connection_1570", rt_order = 1570, rt_name = "inter-group-25-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1570();
  (* rt_role = "connection", rt_spec = "connection_1571", rt_order = 1571, rt_name = "inter-group-25-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1571();
  (* rt_role = "connection", rt_spec = "connection_1572", rt_order = 1572, rt_name = "inter-group-25-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1572();
  (* rt_role = "connection", rt_spec = "connection_1573", rt_order = 1573, rt_name = "inter-group-25-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_25/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1573();
  (* rt_role = "connection", rt_spec = "connection_1574", rt_order = 1574, rt_name = "inter-group-26-27", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1574();
  (* rt_role = "connection", rt_spec = "connection_1575", rt_order = 1575, rt_name = "inter-group-26-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1575();
  (* rt_role = "connection", rt_spec = "connection_1576", rt_order = 1576, rt_name = "inter-group-26-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1576();
  (* rt_role = "connection", rt_spec = "connection_1577", rt_order = 1577, rt_name = "inter-group-26-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1577();
  (* rt_role = "connection", rt_spec = "connection_1578", rt_order = 1578, rt_name = "inter-group-26-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1578();
  (* rt_role = "connection", rt_spec = "connection_1579", rt_order = 1579, rt_name = "inter-group-26-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1579();
  (* rt_role = "connection", rt_spec = "connection_1580", rt_order = 1580, rt_name = "inter-group-26-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1580();
  (* rt_role = "connection", rt_spec = "connection_1581", rt_order = 1581, rt_name = "inter-group-26-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1581();
  (* rt_role = "connection", rt_spec = "connection_1582", rt_order = 1582, rt_name = "inter-group-26-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1582();
  (* rt_role = "connection", rt_spec = "connection_1583", rt_order = 1583, rt_name = "inter-group-26-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1583();
  (* rt_role = "connection", rt_spec = "connection_1584", rt_order = 1584, rt_name = "inter-group-26-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1584();
  (* rt_role = "connection", rt_spec = "connection_1585", rt_order = 1585, rt_name = "inter-group-26-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1585();
  (* rt_role = "connection", rt_spec = "connection_1586", rt_order = 1586, rt_name = "inter-group-26-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1586();
  (* rt_role = "connection", rt_spec = "connection_1587", rt_order = 1587, rt_name = "inter-group-26-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1587();
  (* rt_role = "connection", rt_spec = "connection_1588", rt_order = 1588, rt_name = "inter-group-26-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1588();
  (* rt_role = "connection", rt_spec = "connection_1589", rt_order = 1589, rt_name = "inter-group-26-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1589();
  (* rt_role = "connection", rt_spec = "connection_1590", rt_order = 1590, rt_name = "inter-group-26-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1590();
  (* rt_role = "connection", rt_spec = "connection_1591", rt_order = 1591, rt_name = "inter-group-26-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1591();
  (* rt_role = "connection", rt_spec = "connection_1592", rt_order = 1592, rt_name = "inter-group-26-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1592();
  (* rt_role = "connection", rt_spec = "connection_1593", rt_order = 1593, rt_name = "inter-group-26-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1593();
  (* rt_role = "connection", rt_spec = "connection_1594", rt_order = 1594, rt_name = "inter-group-26-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1594();
  (* rt_role = "connection", rt_spec = "connection_1595", rt_order = 1595, rt_name = "inter-group-26-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1595();
  (* rt_role = "connection", rt_spec = "connection_1596", rt_order = 1596, rt_name = "inter-group-26-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1596();
  (* rt_role = "connection", rt_spec = "connection_1597", rt_order = 1597, rt_name = "inter-group-26-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1597();
  (* rt_role = "connection", rt_spec = "connection_1598", rt_order = 1598, rt_name = "inter-group-26-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1598();
  (* rt_role = "connection", rt_spec = "connection_1599", rt_order = 1599, rt_name = "inter-group-26-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1599();
  (* rt_role = "connection", rt_spec = "connection_1600", rt_order = 1600, rt_name = "inter-group-26-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1600();
  (* rt_role = "connection", rt_spec = "connection_1601", rt_order = 1601, rt_name = "inter-group-26-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1601();
  (* rt_role = "connection", rt_spec = "connection_1602", rt_order = 1602, rt_name = "inter-group-26-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1602();
  (* rt_role = "connection", rt_spec = "connection_1603", rt_order = 1603, rt_name = "inter-group-26-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1603();
  (* rt_role = "connection", rt_spec = "connection_1604", rt_order = 1604, rt_name = "inter-group-26-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1604();
  (* rt_role = "connection", rt_spec = "connection_1605", rt_order = 1605, rt_name = "inter-group-26-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1605();
  (* rt_role = "connection", rt_spec = "connection_1606", rt_order = 1606, rt_name = "inter-group-26-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1606();
  (* rt_role = "connection", rt_spec = "connection_1607", rt_order = 1607, rt_name = "inter-group-26-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1607();
  (* rt_role = "connection", rt_spec = "connection_1608", rt_order = 1608, rt_name = "inter-group-26-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1608();
  (* rt_role = "connection", rt_spec = "connection_1609", rt_order = 1609, rt_name = "inter-group-26-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1609();
  (* rt_role = "connection", rt_spec = "connection_1610", rt_order = 1610, rt_name = "inter-group-26-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1610();
  (* rt_role = "connection", rt_spec = "connection_1611", rt_order = 1611, rt_name = "inter-group-26-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1611();
  (* rt_role = "connection", rt_spec = "connection_1612", rt_order = 1612, rt_name = "inter-group-26-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1612();
  (* rt_role = "connection", rt_spec = "connection_1613", rt_order = 1613, rt_name = "inter-group-26-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1613();
  (* rt_role = "connection", rt_spec = "connection_1614", rt_order = 1614, rt_name = "inter-group-26-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1614();
  (* rt_role = "connection", rt_spec = "connection_1615", rt_order = 1615, rt_name = "inter-group-26-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1615();
  (* rt_role = "connection", rt_spec = "connection_1616", rt_order = 1616, rt_name = "inter-group-26-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1616();
  (* rt_role = "connection", rt_spec = "connection_1617", rt_order = 1617, rt_name = "inter-group-26-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1617();
  (* rt_role = "connection", rt_spec = "connection_1618", rt_order = 1618, rt_name = "inter-group-26-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1618();
  (* rt_role = "connection", rt_spec = "connection_1619", rt_order = 1619, rt_name = "inter-group-26-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1619();
  (* rt_role = "connection", rt_spec = "connection_1620", rt_order = 1620, rt_name = "inter-group-26-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_26/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1620();
  (* rt_role = "connection", rt_spec = "connection_1621", rt_order = 1621, rt_name = "inter-group-27-28", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1621();
  (* rt_role = "connection", rt_spec = "connection_1622", rt_order = 1622, rt_name = "inter-group-27-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1622();
  (* rt_role = "connection", rt_spec = "connection_1623", rt_order = 1623, rt_name = "inter-group-27-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1623();
  (* rt_role = "connection", rt_spec = "connection_1624", rt_order = 1624, rt_name = "inter-group-27-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1624();
  (* rt_role = "connection", rt_spec = "connection_1625", rt_order = 1625, rt_name = "inter-group-27-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1625();
  (* rt_role = "connection", rt_spec = "connection_1626", rt_order = 1626, rt_name = "inter-group-27-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1626();
  (* rt_role = "connection", rt_spec = "connection_1627", rt_order = 1627, rt_name = "inter-group-27-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1627();
  (* rt_role = "connection", rt_spec = "connection_1628", rt_order = 1628, rt_name = "inter-group-27-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1628();
  (* rt_role = "connection", rt_spec = "connection_1629", rt_order = 1629, rt_name = "inter-group-27-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1629();
  (* rt_role = "connection", rt_spec = "connection_1630", rt_order = 1630, rt_name = "inter-group-27-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1630();
  (* rt_role = "connection", rt_spec = "connection_1631", rt_order = 1631, rt_name = "inter-group-27-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1631();
  (* rt_role = "connection", rt_spec = "connection_1632", rt_order = 1632, rt_name = "inter-group-27-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1632();
  (* rt_role = "connection", rt_spec = "connection_1633", rt_order = 1633, rt_name = "inter-group-27-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1633();
  (* rt_role = "connection", rt_spec = "connection_1634", rt_order = 1634, rt_name = "inter-group-27-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1634();
  (* rt_role = "connection", rt_spec = "connection_1635", rt_order = 1635, rt_name = "inter-group-27-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1635();
  (* rt_role = "connection", rt_spec = "connection_1636", rt_order = 1636, rt_name = "inter-group-27-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1636();
  (* rt_role = "connection", rt_spec = "connection_1637", rt_order = 1637, rt_name = "inter-group-27-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1637();
  (* rt_role = "connection", rt_spec = "connection_1638", rt_order = 1638, rt_name = "inter-group-27-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1638();
  (* rt_role = "connection", rt_spec = "connection_1639", rt_order = 1639, rt_name = "inter-group-27-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1639();
  (* rt_role = "connection", rt_spec = "connection_1640", rt_order = 1640, rt_name = "inter-group-27-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1640();
  (* rt_role = "connection", rt_spec = "connection_1641", rt_order = 1641, rt_name = "inter-group-27-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1641();
  (* rt_role = "connection", rt_spec = "connection_1642", rt_order = 1642, rt_name = "inter-group-27-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1642();
  (* rt_role = "connection", rt_spec = "connection_1643", rt_order = 1643, rt_name = "inter-group-27-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1643();
  (* rt_role = "connection", rt_spec = "connection_1644", rt_order = 1644, rt_name = "inter-group-27-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1644();
  (* rt_role = "connection", rt_spec = "connection_1645", rt_order = 1645, rt_name = "inter-group-27-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1645();
  (* rt_role = "connection", rt_spec = "connection_1646", rt_order = 1646, rt_name = "inter-group-27-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1646();
  (* rt_role = "connection", rt_spec = "connection_1647", rt_order = 1647, rt_name = "inter-group-27-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1647();
  (* rt_role = "connection", rt_spec = "connection_1648", rt_order = 1648, rt_name = "inter-group-27-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1648();
  (* rt_role = "connection", rt_spec = "connection_1649", rt_order = 1649, rt_name = "inter-group-27-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1649();
  (* rt_role = "connection", rt_spec = "connection_1650", rt_order = 1650, rt_name = "inter-group-27-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1650();
  (* rt_role = "connection", rt_spec = "connection_1651", rt_order = 1651, rt_name = "inter-group-27-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1651();
  (* rt_role = "connection", rt_spec = "connection_1652", rt_order = 1652, rt_name = "inter-group-27-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1652();
  (* rt_role = "connection", rt_spec = "connection_1653", rt_order = 1653, rt_name = "inter-group-27-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1653();
  (* rt_role = "connection", rt_spec = "connection_1654", rt_order = 1654, rt_name = "inter-group-27-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1654();
  (* rt_role = "connection", rt_spec = "connection_1655", rt_order = 1655, rt_name = "inter-group-27-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1655();
  (* rt_role = "connection", rt_spec = "connection_1656", rt_order = 1656, rt_name = "inter-group-27-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1656();
  (* rt_role = "connection", rt_spec = "connection_1657", rt_order = 1657, rt_name = "inter-group-27-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1657();
  (* rt_role = "connection", rt_spec = "connection_1658", rt_order = 1658, rt_name = "inter-group-27-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1658();
  (* rt_role = "connection", rt_spec = "connection_1659", rt_order = 1659, rt_name = "inter-group-27-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1659();
  (* rt_role = "connection", rt_spec = "connection_1660", rt_order = 1660, rt_name = "inter-group-27-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1660();
  (* rt_role = "connection", rt_spec = "connection_1661", rt_order = 1661, rt_name = "inter-group-27-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1661();
  (* rt_role = "connection", rt_spec = "connection_1662", rt_order = 1662, rt_name = "inter-group-27-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1662();
  (* rt_role = "connection", rt_spec = "connection_1663", rt_order = 1663, rt_name = "inter-group-27-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1663();
  (* rt_role = "connection", rt_spec = "connection_1664", rt_order = 1664, rt_name = "inter-group-27-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1664();
  (* rt_role = "connection", rt_spec = "connection_1665", rt_order = 1665, rt_name = "inter-group-27-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1665();
  (* rt_role = "connection", rt_spec = "connection_1666", rt_order = 1666, rt_name = "inter-group-27-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_27/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1666();
  (* rt_role = "connection", rt_spec = "connection_1667", rt_order = 1667, rt_name = "inter-group-28-29", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1667();
  (* rt_role = "connection", rt_spec = "connection_1668", rt_order = 1668, rt_name = "inter-group-28-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1668();
  (* rt_role = "connection", rt_spec = "connection_1669", rt_order = 1669, rt_name = "inter-group-28-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1669();
  (* rt_role = "connection", rt_spec = "connection_1670", rt_order = 1670, rt_name = "inter-group-28-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1670();
  (* rt_role = "connection", rt_spec = "connection_1671", rt_order = 1671, rt_name = "inter-group-28-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1671();
  (* rt_role = "connection", rt_spec = "connection_1672", rt_order = 1672, rt_name = "inter-group-28-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1672();
  (* rt_role = "connection", rt_spec = "connection_1673", rt_order = 1673, rt_name = "inter-group-28-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1673();
  (* rt_role = "connection", rt_spec = "connection_1674", rt_order = 1674, rt_name = "inter-group-28-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1674();
  (* rt_role = "connection", rt_spec = "connection_1675", rt_order = 1675, rt_name = "inter-group-28-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1675();
  (* rt_role = "connection", rt_spec = "connection_1676", rt_order = 1676, rt_name = "inter-group-28-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1676();
  (* rt_role = "connection", rt_spec = "connection_1677", rt_order = 1677, rt_name = "inter-group-28-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1677();
  (* rt_role = "connection", rt_spec = "connection_1678", rt_order = 1678, rt_name = "inter-group-28-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1678();
  (* rt_role = "connection", rt_spec = "connection_1679", rt_order = 1679, rt_name = "inter-group-28-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1679();
  (* rt_role = "connection", rt_spec = "connection_1680", rt_order = 1680, rt_name = "inter-group-28-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1680();
  (* rt_role = "connection", rt_spec = "connection_1681", rt_order = 1681, rt_name = "inter-group-28-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1681();
  (* rt_role = "connection", rt_spec = "connection_1682", rt_order = 1682, rt_name = "inter-group-28-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1682();
  (* rt_role = "connection", rt_spec = "connection_1683", rt_order = 1683, rt_name = "inter-group-28-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1683();
  (* rt_role = "connection", rt_spec = "connection_1684", rt_order = 1684, rt_name = "inter-group-28-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1684();
  (* rt_role = "connection", rt_spec = "connection_1685", rt_order = 1685, rt_name = "inter-group-28-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1685();
  (* rt_role = "connection", rt_spec = "connection_1686", rt_order = 1686, rt_name = "inter-group-28-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1686();
  (* rt_role = "connection", rt_spec = "connection_1687", rt_order = 1687, rt_name = "inter-group-28-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1687();
  (* rt_role = "connection", rt_spec = "connection_1688", rt_order = 1688, rt_name = "inter-group-28-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1688();
  (* rt_role = "connection", rt_spec = "connection_1689", rt_order = 1689, rt_name = "inter-group-28-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1689();
  (* rt_role = "connection", rt_spec = "connection_1690", rt_order = 1690, rt_name = "inter-group-28-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1690();
  (* rt_role = "connection", rt_spec = "connection_1691", rt_order = 1691, rt_name = "inter-group-28-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1691();
  (* rt_role = "connection", rt_spec = "connection_1692", rt_order = 1692, rt_name = "inter-group-28-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1692();
  (* rt_role = "connection", rt_spec = "connection_1693", rt_order = 1693, rt_name = "inter-group-28-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1693();
  (* rt_role = "connection", rt_spec = "connection_1694", rt_order = 1694, rt_name = "inter-group-28-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1694();
  (* rt_role = "connection", rt_spec = "connection_1695", rt_order = 1695, rt_name = "inter-group-28-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1695();
  (* rt_role = "connection", rt_spec = "connection_1696", rt_order = 1696, rt_name = "inter-group-28-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1696();
  (* rt_role = "connection", rt_spec = "connection_1697", rt_order = 1697, rt_name = "inter-group-28-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1697();
  (* rt_role = "connection", rt_spec = "connection_1698", rt_order = 1698, rt_name = "inter-group-28-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1698();
  (* rt_role = "connection", rt_spec = "connection_1699", rt_order = 1699, rt_name = "inter-group-28-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1699();
  (* rt_role = "connection", rt_spec = "connection_1700", rt_order = 1700, rt_name = "inter-group-28-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1700();
  (* rt_role = "connection", rt_spec = "connection_1701", rt_order = 1701, rt_name = "inter-group-28-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1701();
  (* rt_role = "connection", rt_spec = "connection_1702", rt_order = 1702, rt_name = "inter-group-28-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1702();
  (* rt_role = "connection", rt_spec = "connection_1703", rt_order = 1703, rt_name = "inter-group-28-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1703();
  (* rt_role = "connection", rt_spec = "connection_1704", rt_order = 1704, rt_name = "inter-group-28-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1704();
  (* rt_role = "connection", rt_spec = "connection_1705", rt_order = 1705, rt_name = "inter-group-28-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1705();
  (* rt_role = "connection", rt_spec = "connection_1706", rt_order = 1706, rt_name = "inter-group-28-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1706();
  (* rt_role = "connection", rt_spec = "connection_1707", rt_order = 1707, rt_name = "inter-group-28-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1707();
  (* rt_role = "connection", rt_spec = "connection_1708", rt_order = 1708, rt_name = "inter-group-28-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1708();
  (* rt_role = "connection", rt_spec = "connection_1709", rt_order = 1709, rt_name = "inter-group-28-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1709();
  (* rt_role = "connection", rt_spec = "connection_1710", rt_order = 1710, rt_name = "inter-group-28-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1710();
  (* rt_role = "connection", rt_spec = "connection_1711", rt_order = 1711, rt_name = "inter-group-28-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_28/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1711();
  (* rt_role = "connection", rt_spec = "connection_1712", rt_order = 1712, rt_name = "inter-group-29-30", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1712();
  (* rt_role = "connection", rt_spec = "connection_1713", rt_order = 1713, rt_name = "inter-group-29-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1713();
  (* rt_role = "connection", rt_spec = "connection_1714", rt_order = 1714, rt_name = "inter-group-29-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1714();
  (* rt_role = "connection", rt_spec = "connection_1715", rt_order = 1715, rt_name = "inter-group-29-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1715();
  (* rt_role = "connection", rt_spec = "connection_1716", rt_order = 1716, rt_name = "inter-group-29-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1716();
  (* rt_role = "connection", rt_spec = "connection_1717", rt_order = 1717, rt_name = "inter-group-29-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1717();
  (* rt_role = "connection", rt_spec = "connection_1718", rt_order = 1718, rt_name = "inter-group-29-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1718();
  (* rt_role = "connection", rt_spec = "connection_1719", rt_order = 1719, rt_name = "inter-group-29-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1719();
  (* rt_role = "connection", rt_spec = "connection_1720", rt_order = 1720, rt_name = "inter-group-29-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1720();
  (* rt_role = "connection", rt_spec = "connection_1721", rt_order = 1721, rt_name = "inter-group-29-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1721();
  (* rt_role = "connection", rt_spec = "connection_1722", rt_order = 1722, rt_name = "inter-group-29-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1722();
  (* rt_role = "connection", rt_spec = "connection_1723", rt_order = 1723, rt_name = "inter-group-29-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1723();
  (* rt_role = "connection", rt_spec = "connection_1724", rt_order = 1724, rt_name = "inter-group-29-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1724();
  (* rt_role = "connection", rt_spec = "connection_1725", rt_order = 1725, rt_name = "inter-group-29-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1725();
  (* rt_role = "connection", rt_spec = "connection_1726", rt_order = 1726, rt_name = "inter-group-29-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1726();
  (* rt_role = "connection", rt_spec = "connection_1727", rt_order = 1727, rt_name = "inter-group-29-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1727();
  (* rt_role = "connection", rt_spec = "connection_1728", rt_order = 1728, rt_name = "inter-group-29-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1728();
  (* rt_role = "connection", rt_spec = "connection_1729", rt_order = 1729, rt_name = "inter-group-29-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1729();
  (* rt_role = "connection", rt_spec = "connection_1730", rt_order = 1730, rt_name = "inter-group-29-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1730();
  (* rt_role = "connection", rt_spec = "connection_1731", rt_order = 1731, rt_name = "inter-group-29-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1731();
  (* rt_role = "connection", rt_spec = "connection_1732", rt_order = 1732, rt_name = "inter-group-29-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1732();
  (* rt_role = "connection", rt_spec = "connection_1733", rt_order = 1733, rt_name = "inter-group-29-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1733();
  (* rt_role = "connection", rt_spec = "connection_1734", rt_order = 1734, rt_name = "inter-group-29-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1734();
  (* rt_role = "connection", rt_spec = "connection_1735", rt_order = 1735, rt_name = "inter-group-29-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1735();
  (* rt_role = "connection", rt_spec = "connection_1736", rt_order = 1736, rt_name = "inter-group-29-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1736();
  (* rt_role = "connection", rt_spec = "connection_1737", rt_order = 1737, rt_name = "inter-group-29-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1737();
  (* rt_role = "connection", rt_spec = "connection_1738", rt_order = 1738, rt_name = "inter-group-29-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1738();
  (* rt_role = "connection", rt_spec = "connection_1739", rt_order = 1739, rt_name = "inter-group-29-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1739();
  (* rt_role = "connection", rt_spec = "connection_1740", rt_order = 1740, rt_name = "inter-group-29-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1740();
  (* rt_role = "connection", rt_spec = "connection_1741", rt_order = 1741, rt_name = "inter-group-29-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1741();
  (* rt_role = "connection", rt_spec = "connection_1742", rt_order = 1742, rt_name = "inter-group-29-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1742();
  (* rt_role = "connection", rt_spec = "connection_1743", rt_order = 1743, rt_name = "inter-group-29-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1743();
  (* rt_role = "connection", rt_spec = "connection_1744", rt_order = 1744, rt_name = "inter-group-29-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1744();
  (* rt_role = "connection", rt_spec = "connection_1745", rt_order = 1745, rt_name = "inter-group-29-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1745();
  (* rt_role = "connection", rt_spec = "connection_1746", rt_order = 1746, rt_name = "inter-group-29-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1746();
  (* rt_role = "connection", rt_spec = "connection_1747", rt_order = 1747, rt_name = "inter-group-29-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1747();
  (* rt_role = "connection", rt_spec = "connection_1748", rt_order = 1748, rt_name = "inter-group-29-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1748();
  (* rt_role = "connection", rt_spec = "connection_1749", rt_order = 1749, rt_name = "inter-group-29-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1749();
  (* rt_role = "connection", rt_spec = "connection_1750", rt_order = 1750, rt_name = "inter-group-29-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1750();
  (* rt_role = "connection", rt_spec = "connection_1751", rt_order = 1751, rt_name = "inter-group-29-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1751();
  (* rt_role = "connection", rt_spec = "connection_1752", rt_order = 1752, rt_name = "inter-group-29-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1752();
  (* rt_role = "connection", rt_spec = "connection_1753", rt_order = 1753, rt_name = "inter-group-29-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1753();
  (* rt_role = "connection", rt_spec = "connection_1754", rt_order = 1754, rt_name = "inter-group-29-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1754();
  (* rt_role = "connection", rt_spec = "connection_1755", rt_order = 1755, rt_name = "inter-group-29-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_29/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1755();
  (* rt_role = "connection", rt_spec = "connection_1756", rt_order = 1756, rt_name = "inter-group-30-31", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1756();
  (* rt_role = "connection", rt_spec = "connection_1757", rt_order = 1757, rt_name = "inter-group-30-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1757();
  (* rt_role = "connection", rt_spec = "connection_1758", rt_order = 1758, rt_name = "inter-group-30-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1758();
  (* rt_role = "connection", rt_spec = "connection_1759", rt_order = 1759, rt_name = "inter-group-30-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1759();
  (* rt_role = "connection", rt_spec = "connection_1760", rt_order = 1760, rt_name = "inter-group-30-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1760();
  (* rt_role = "connection", rt_spec = "connection_1761", rt_order = 1761, rt_name = "inter-group-30-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1761();
  (* rt_role = "connection", rt_spec = "connection_1762", rt_order = 1762, rt_name = "inter-group-30-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1762();
  (* rt_role = "connection", rt_spec = "connection_1763", rt_order = 1763, rt_name = "inter-group-30-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1763();
  (* rt_role = "connection", rt_spec = "connection_1764", rt_order = 1764, rt_name = "inter-group-30-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1764();
  (* rt_role = "connection", rt_spec = "connection_1765", rt_order = 1765, rt_name = "inter-group-30-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1765();
  (* rt_role = "connection", rt_spec = "connection_1766", rt_order = 1766, rt_name = "inter-group-30-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1766();
  (* rt_role = "connection", rt_spec = "connection_1767", rt_order = 1767, rt_name = "inter-group-30-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1767();
  (* rt_role = "connection", rt_spec = "connection_1768", rt_order = 1768, rt_name = "inter-group-30-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1768();
  (* rt_role = "connection", rt_spec = "connection_1769", rt_order = 1769, rt_name = "inter-group-30-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1769();
  (* rt_role = "connection", rt_spec = "connection_1770", rt_order = 1770, rt_name = "inter-group-30-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1770();
  (* rt_role = "connection", rt_spec = "connection_1771", rt_order = 1771, rt_name = "inter-group-30-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1771();
  (* rt_role = "connection", rt_spec = "connection_1772", rt_order = 1772, rt_name = "inter-group-30-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1772();
  (* rt_role = "connection", rt_spec = "connection_1773", rt_order = 1773, rt_name = "inter-group-30-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1773();
  (* rt_role = "connection", rt_spec = "connection_1774", rt_order = 1774, rt_name = "inter-group-30-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1774();
  (* rt_role = "connection", rt_spec = "connection_1775", rt_order = 1775, rt_name = "inter-group-30-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1775();
  (* rt_role = "connection", rt_spec = "connection_1776", rt_order = 1776, rt_name = "inter-group-30-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1776();
  (* rt_role = "connection", rt_spec = "connection_1777", rt_order = 1777, rt_name = "inter-group-30-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1777();
  (* rt_role = "connection", rt_spec = "connection_1778", rt_order = 1778, rt_name = "inter-group-30-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1778();
  (* rt_role = "connection", rt_spec = "connection_1779", rt_order = 1779, rt_name = "inter-group-30-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1779();
  (* rt_role = "connection", rt_spec = "connection_1780", rt_order = 1780, rt_name = "inter-group-30-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1780();
  (* rt_role = "connection", rt_spec = "connection_1781", rt_order = 1781, rt_name = "inter-group-30-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1781();
  (* rt_role = "connection", rt_spec = "connection_1782", rt_order = 1782, rt_name = "inter-group-30-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1782();
  (* rt_role = "connection", rt_spec = "connection_1783", rt_order = 1783, rt_name = "inter-group-30-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1783();
  (* rt_role = "connection", rt_spec = "connection_1784", rt_order = 1784, rt_name = "inter-group-30-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1784();
  (* rt_role = "connection", rt_spec = "connection_1785", rt_order = 1785, rt_name = "inter-group-30-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1785();
  (* rt_role = "connection", rt_spec = "connection_1786", rt_order = 1786, rt_name = "inter-group-30-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1786();
  (* rt_role = "connection", rt_spec = "connection_1787", rt_order = 1787, rt_name = "inter-group-30-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1787();
  (* rt_role = "connection", rt_spec = "connection_1788", rt_order = 1788, rt_name = "inter-group-30-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1788();
  (* rt_role = "connection", rt_spec = "connection_1789", rt_order = 1789, rt_name = "inter-group-30-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1789();
  (* rt_role = "connection", rt_spec = "connection_1790", rt_order = 1790, rt_name = "inter-group-30-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1790();
  (* rt_role = "connection", rt_spec = "connection_1791", rt_order = 1791, rt_name = "inter-group-30-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1791();
  (* rt_role = "connection", rt_spec = "connection_1792", rt_order = 1792, rt_name = "inter-group-30-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1792();
  (* rt_role = "connection", rt_spec = "connection_1793", rt_order = 1793, rt_name = "inter-group-30-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1793();
  (* rt_role = "connection", rt_spec = "connection_1794", rt_order = 1794, rt_name = "inter-group-30-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1794();
  (* rt_role = "connection", rt_spec = "connection_1795", rt_order = 1795, rt_name = "inter-group-30-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1795();
  (* rt_role = "connection", rt_spec = "connection_1796", rt_order = 1796, rt_name = "inter-group-30-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1796();
  (* rt_role = "connection", rt_spec = "connection_1797", rt_order = 1797, rt_name = "inter-group-30-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1797();
  (* rt_role = "connection", rt_spec = "connection_1798", rt_order = 1798, rt_name = "inter-group-30-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_30/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1798();
  (* rt_role = "connection", rt_spec = "connection_1799", rt_order = 1799, rt_name = "inter-group-31-32", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1799();
  (* rt_role = "connection", rt_spec = "connection_1800", rt_order = 1800, rt_name = "inter-group-31-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1800();
  (* rt_role = "connection", rt_spec = "connection_1801", rt_order = 1801, rt_name = "inter-group-31-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1801();
  (* rt_role = "connection", rt_spec = "connection_1802", rt_order = 1802, rt_name = "inter-group-31-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1802();
  (* rt_role = "connection", rt_spec = "connection_1803", rt_order = 1803, rt_name = "inter-group-31-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1803();
  (* rt_role = "connection", rt_spec = "connection_1804", rt_order = 1804, rt_name = "inter-group-31-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1804();
  (* rt_role = "connection", rt_spec = "connection_1805", rt_order = 1805, rt_name = "inter-group-31-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1805();
  (* rt_role = "connection", rt_spec = "connection_1806", rt_order = 1806, rt_name = "inter-group-31-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1806();
  (* rt_role = "connection", rt_spec = "connection_1807", rt_order = 1807, rt_name = "inter-group-31-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1807();
  (* rt_role = "connection", rt_spec = "connection_1808", rt_order = 1808, rt_name = "inter-group-31-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1808();
  (* rt_role = "connection", rt_spec = "connection_1809", rt_order = 1809, rt_name = "inter-group-31-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1809();
  (* rt_role = "connection", rt_spec = "connection_1810", rt_order = 1810, rt_name = "inter-group-31-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1810();
  (* rt_role = "connection", rt_spec = "connection_1811", rt_order = 1811, rt_name = "inter-group-31-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1811();
  (* rt_role = "connection", rt_spec = "connection_1812", rt_order = 1812, rt_name = "inter-group-31-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1812();
  (* rt_role = "connection", rt_spec = "connection_1813", rt_order = 1813, rt_name = "inter-group-31-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1813();
  (* rt_role = "connection", rt_spec = "connection_1814", rt_order = 1814, rt_name = "inter-group-31-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1814();
  (* rt_role = "connection", rt_spec = "connection_1815", rt_order = 1815, rt_name = "inter-group-31-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1815();
  (* rt_role = "connection", rt_spec = "connection_1816", rt_order = 1816, rt_name = "inter-group-31-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1816();
  (* rt_role = "connection", rt_spec = "connection_1817", rt_order = 1817, rt_name = "inter-group-31-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1817();
  (* rt_role = "connection", rt_spec = "connection_1818", rt_order = 1818, rt_name = "inter-group-31-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1818();
  (* rt_role = "connection", rt_spec = "connection_1819", rt_order = 1819, rt_name = "inter-group-31-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1819();
  (* rt_role = "connection", rt_spec = "connection_1820", rt_order = 1820, rt_name = "inter-group-31-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1820();
  (* rt_role = "connection", rt_spec = "connection_1821", rt_order = 1821, rt_name = "inter-group-31-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1821();
  (* rt_role = "connection", rt_spec = "connection_1822", rt_order = 1822, rt_name = "inter-group-31-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1822();
  (* rt_role = "connection", rt_spec = "connection_1823", rt_order = 1823, rt_name = "inter-group-31-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1823();
  (* rt_role = "connection", rt_spec = "connection_1824", rt_order = 1824, rt_name = "inter-group-31-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1824();
  (* rt_role = "connection", rt_spec = "connection_1825", rt_order = 1825, rt_name = "inter-group-31-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1825();
  (* rt_role = "connection", rt_spec = "connection_1826", rt_order = 1826, rt_name = "inter-group-31-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1826();
  (* rt_role = "connection", rt_spec = "connection_1827", rt_order = 1827, rt_name = "inter-group-31-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1827();
  (* rt_role = "connection", rt_spec = "connection_1828", rt_order = 1828, rt_name = "inter-group-31-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1828();
  (* rt_role = "connection", rt_spec = "connection_1829", rt_order = 1829, rt_name = "inter-group-31-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1829();
  (* rt_role = "connection", rt_spec = "connection_1830", rt_order = 1830, rt_name = "inter-group-31-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1830();
  (* rt_role = "connection", rt_spec = "connection_1831", rt_order = 1831, rt_name = "inter-group-31-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1831();
  (* rt_role = "connection", rt_spec = "connection_1832", rt_order = 1832, rt_name = "inter-group-31-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1832();
  (* rt_role = "connection", rt_spec = "connection_1833", rt_order = 1833, rt_name = "inter-group-31-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1833();
  (* rt_role = "connection", rt_spec = "connection_1834", rt_order = 1834, rt_name = "inter-group-31-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1834();
  (* rt_role = "connection", rt_spec = "connection_1835", rt_order = 1835, rt_name = "inter-group-31-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1835();
  (* rt_role = "connection", rt_spec = "connection_1836", rt_order = 1836, rt_name = "inter-group-31-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1836();
  (* rt_role = "connection", rt_spec = "connection_1837", rt_order = 1837, rt_name = "inter-group-31-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1837();
  (* rt_role = "connection", rt_spec = "connection_1838", rt_order = 1838, rt_name = "inter-group-31-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1838();
  (* rt_role = "connection", rt_spec = "connection_1839", rt_order = 1839, rt_name = "inter-group-31-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1839();
  (* rt_role = "connection", rt_spec = "connection_1840", rt_order = 1840, rt_name = "inter-group-31-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_31/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1840();
  (* rt_role = "connection", rt_spec = "connection_1841", rt_order = 1841, rt_name = "inter-group-32-33", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1841();
  (* rt_role = "connection", rt_spec = "connection_1842", rt_order = 1842, rt_name = "inter-group-32-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1842();
  (* rt_role = "connection", rt_spec = "connection_1843", rt_order = 1843, rt_name = "inter-group-32-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1843();
  (* rt_role = "connection", rt_spec = "connection_1844", rt_order = 1844, rt_name = "inter-group-32-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1844();
  (* rt_role = "connection", rt_spec = "connection_1845", rt_order = 1845, rt_name = "inter-group-32-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1845();
  (* rt_role = "connection", rt_spec = "connection_1846", rt_order = 1846, rt_name = "inter-group-32-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1846();
  (* rt_role = "connection", rt_spec = "connection_1847", rt_order = 1847, rt_name = "inter-group-32-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1847();
  (* rt_role = "connection", rt_spec = "connection_1848", rt_order = 1848, rt_name = "inter-group-32-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1848();
  (* rt_role = "connection", rt_spec = "connection_1849", rt_order = 1849, rt_name = "inter-group-32-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1849();
  (* rt_role = "connection", rt_spec = "connection_1850", rt_order = 1850, rt_name = "inter-group-32-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1850();
  (* rt_role = "connection", rt_spec = "connection_1851", rt_order = 1851, rt_name = "inter-group-32-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1851();
  (* rt_role = "connection", rt_spec = "connection_1852", rt_order = 1852, rt_name = "inter-group-32-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1852();
  (* rt_role = "connection", rt_spec = "connection_1853", rt_order = 1853, rt_name = "inter-group-32-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1853();
  (* rt_role = "connection", rt_spec = "connection_1854", rt_order = 1854, rt_name = "inter-group-32-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1854();
  (* rt_role = "connection", rt_spec = "connection_1855", rt_order = 1855, rt_name = "inter-group-32-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1855();
  (* rt_role = "connection", rt_spec = "connection_1856", rt_order = 1856, rt_name = "inter-group-32-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1856();
  (* rt_role = "connection", rt_spec = "connection_1857", rt_order = 1857, rt_name = "inter-group-32-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1857();
  (* rt_role = "connection", rt_spec = "connection_1858", rt_order = 1858, rt_name = "inter-group-32-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1858();
  (* rt_role = "connection", rt_spec = "connection_1859", rt_order = 1859, rt_name = "inter-group-32-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1859();
  (* rt_role = "connection", rt_spec = "connection_1860", rt_order = 1860, rt_name = "inter-group-32-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1860();
  (* rt_role = "connection", rt_spec = "connection_1861", rt_order = 1861, rt_name = "inter-group-32-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1861();
  (* rt_role = "connection", rt_spec = "connection_1862", rt_order = 1862, rt_name = "inter-group-32-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1862();
  (* rt_role = "connection", rt_spec = "connection_1863", rt_order = 1863, rt_name = "inter-group-32-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1863();
  (* rt_role = "connection", rt_spec = "connection_1864", rt_order = 1864, rt_name = "inter-group-32-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1864();
  (* rt_role = "connection", rt_spec = "connection_1865", rt_order = 1865, rt_name = "inter-group-32-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1865();
  (* rt_role = "connection", rt_spec = "connection_1866", rt_order = 1866, rt_name = "inter-group-32-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1866();
  (* rt_role = "connection", rt_spec = "connection_1867", rt_order = 1867, rt_name = "inter-group-32-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1867();
  (* rt_role = "connection", rt_spec = "connection_1868", rt_order = 1868, rt_name = "inter-group-32-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1868();
  (* rt_role = "connection", rt_spec = "connection_1869", rt_order = 1869, rt_name = "inter-group-32-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1869();
  (* rt_role = "connection", rt_spec = "connection_1870", rt_order = 1870, rt_name = "inter-group-32-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1870();
  (* rt_role = "connection", rt_spec = "connection_1871", rt_order = 1871, rt_name = "inter-group-32-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1871();
  (* rt_role = "connection", rt_spec = "connection_1872", rt_order = 1872, rt_name = "inter-group-32-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1872();
  (* rt_role = "connection", rt_spec = "connection_1873", rt_order = 1873, rt_name = "inter-group-32-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1873();
  (* rt_role = "connection", rt_spec = "connection_1874", rt_order = 1874, rt_name = "inter-group-32-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1874();
  (* rt_role = "connection", rt_spec = "connection_1875", rt_order = 1875, rt_name = "inter-group-32-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1875();
  (* rt_role = "connection", rt_spec = "connection_1876", rt_order = 1876, rt_name = "inter-group-32-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1876();
  (* rt_role = "connection", rt_spec = "connection_1877", rt_order = 1877, rt_name = "inter-group-32-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1877();
  (* rt_role = "connection", rt_spec = "connection_1878", rt_order = 1878, rt_name = "inter-group-32-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1878();
  (* rt_role = "connection", rt_spec = "connection_1879", rt_order = 1879, rt_name = "inter-group-32-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1879();
  (* rt_role = "connection", rt_spec = "connection_1880", rt_order = 1880, rt_name = "inter-group-32-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1880();
  (* rt_role = "connection", rt_spec = "connection_1881", rt_order = 1881, rt_name = "inter-group-32-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_32/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1881();
  (* rt_role = "connection", rt_spec = "connection_1882", rt_order = 1882, rt_name = "inter-group-33-34", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1882();
  (* rt_role = "connection", rt_spec = "connection_1883", rt_order = 1883, rt_name = "inter-group-33-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1883();
  (* rt_role = "connection", rt_spec = "connection_1884", rt_order = 1884, rt_name = "inter-group-33-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1884();
  (* rt_role = "connection", rt_spec = "connection_1885", rt_order = 1885, rt_name = "inter-group-33-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1885();
  (* rt_role = "connection", rt_spec = "connection_1886", rt_order = 1886, rt_name = "inter-group-33-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1886();
  (* rt_role = "connection", rt_spec = "connection_1887", rt_order = 1887, rt_name = "inter-group-33-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1887();
  (* rt_role = "connection", rt_spec = "connection_1888", rt_order = 1888, rt_name = "inter-group-33-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1888();
  (* rt_role = "connection", rt_spec = "connection_1889", rt_order = 1889, rt_name = "inter-group-33-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1889();
  (* rt_role = "connection", rt_spec = "connection_1890", rt_order = 1890, rt_name = "inter-group-33-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1890();
  (* rt_role = "connection", rt_spec = "connection_1891", rt_order = 1891, rt_name = "inter-group-33-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1891();
  (* rt_role = "connection", rt_spec = "connection_1892", rt_order = 1892, rt_name = "inter-group-33-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1892();
  (* rt_role = "connection", rt_spec = "connection_1893", rt_order = 1893, rt_name = "inter-group-33-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1893();
  (* rt_role = "connection", rt_spec = "connection_1894", rt_order = 1894, rt_name = "inter-group-33-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1894();
  (* rt_role = "connection", rt_spec = "connection_1895", rt_order = 1895, rt_name = "inter-group-33-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1895();
  (* rt_role = "connection", rt_spec = "connection_1896", rt_order = 1896, rt_name = "inter-group-33-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1896();
  (* rt_role = "connection", rt_spec = "connection_1897", rt_order = 1897, rt_name = "inter-group-33-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1897();
  (* rt_role = "connection", rt_spec = "connection_1898", rt_order = 1898, rt_name = "inter-group-33-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1898();
  (* rt_role = "connection", rt_spec = "connection_1899", rt_order = 1899, rt_name = "inter-group-33-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1899();
  (* rt_role = "connection", rt_spec = "connection_1900", rt_order = 1900, rt_name = "inter-group-33-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1900();
  (* rt_role = "connection", rt_spec = "connection_1901", rt_order = 1901, rt_name = "inter-group-33-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1901();
  (* rt_role = "connection", rt_spec = "connection_1902", rt_order = 1902, rt_name = "inter-group-33-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1902();
  (* rt_role = "connection", rt_spec = "connection_1903", rt_order = 1903, rt_name = "inter-group-33-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1903();
  (* rt_role = "connection", rt_spec = "connection_1904", rt_order = 1904, rt_name = "inter-group-33-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1904();
  (* rt_role = "connection", rt_spec = "connection_1905", rt_order = 1905, rt_name = "inter-group-33-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1905();
  (* rt_role = "connection", rt_spec = "connection_1906", rt_order = 1906, rt_name = "inter-group-33-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1906();
  (* rt_role = "connection", rt_spec = "connection_1907", rt_order = 1907, rt_name = "inter-group-33-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1907();
  (* rt_role = "connection", rt_spec = "connection_1908", rt_order = 1908, rt_name = "inter-group-33-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1908();
  (* rt_role = "connection", rt_spec = "connection_1909", rt_order = 1909, rt_name = "inter-group-33-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1909();
  (* rt_role = "connection", rt_spec = "connection_1910", rt_order = 1910, rt_name = "inter-group-33-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1910();
  (* rt_role = "connection", rt_spec = "connection_1911", rt_order = 1911, rt_name = "inter-group-33-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1911();
  (* rt_role = "connection", rt_spec = "connection_1912", rt_order = 1912, rt_name = "inter-group-33-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1912();
  (* rt_role = "connection", rt_spec = "connection_1913", rt_order = 1913, rt_name = "inter-group-33-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1913();
  (* rt_role = "connection", rt_spec = "connection_1914", rt_order = 1914, rt_name = "inter-group-33-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1914();
  (* rt_role = "connection", rt_spec = "connection_1915", rt_order = 1915, rt_name = "inter-group-33-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1915();
  (* rt_role = "connection", rt_spec = "connection_1916", rt_order = 1916, rt_name = "inter-group-33-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1916();
  (* rt_role = "connection", rt_spec = "connection_1917", rt_order = 1917, rt_name = "inter-group-33-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1917();
  (* rt_role = "connection", rt_spec = "connection_1918", rt_order = 1918, rt_name = "inter-group-33-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1918();
  (* rt_role = "connection", rt_spec = "connection_1919", rt_order = 1919, rt_name = "inter-group-33-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1919();
  (* rt_role = "connection", rt_spec = "connection_1920", rt_order = 1920, rt_name = "inter-group-33-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1920();
  (* rt_role = "connection", rt_spec = "connection_1921", rt_order = 1921, rt_name = "inter-group-33-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_33/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1921();
  (* rt_role = "connection", rt_spec = "connection_1922", rt_order = 1922, rt_name = "inter-group-34-35", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1922();
  (* rt_role = "connection", rt_spec = "connection_1923", rt_order = 1923, rt_name = "inter-group-34-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1923();
  (* rt_role = "connection", rt_spec = "connection_1924", rt_order = 1924, rt_name = "inter-group-34-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1924();
  (* rt_role = "connection", rt_spec = "connection_1925", rt_order = 1925, rt_name = "inter-group-34-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1925();
  (* rt_role = "connection", rt_spec = "connection_1926", rt_order = 1926, rt_name = "inter-group-34-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1926();
  (* rt_role = "connection", rt_spec = "connection_1927", rt_order = 1927, rt_name = "inter-group-34-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1927();
  (* rt_role = "connection", rt_spec = "connection_1928", rt_order = 1928, rt_name = "inter-group-34-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1928();
  (* rt_role = "connection", rt_spec = "connection_1929", rt_order = 1929, rt_name = "inter-group-34-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1929();
  (* rt_role = "connection", rt_spec = "connection_1930", rt_order = 1930, rt_name = "inter-group-34-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1930();
  (* rt_role = "connection", rt_spec = "connection_1931", rt_order = 1931, rt_name = "inter-group-34-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1931();
  (* rt_role = "connection", rt_spec = "connection_1932", rt_order = 1932, rt_name = "inter-group-34-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1932();
  (* rt_role = "connection", rt_spec = "connection_1933", rt_order = 1933, rt_name = "inter-group-34-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1933();
  (* rt_role = "connection", rt_spec = "connection_1934", rt_order = 1934, rt_name = "inter-group-34-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1934();
  (* rt_role = "connection", rt_spec = "connection_1935", rt_order = 1935, rt_name = "inter-group-34-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1935();
  (* rt_role = "connection", rt_spec = "connection_1936", rt_order = 1936, rt_name = "inter-group-34-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1936();
  (* rt_role = "connection", rt_spec = "connection_1937", rt_order = 1937, rt_name = "inter-group-34-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1937();
  (* rt_role = "connection", rt_spec = "connection_1938", rt_order = 1938, rt_name = "inter-group-34-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1938();
  (* rt_role = "connection", rt_spec = "connection_1939", rt_order = 1939, rt_name = "inter-group-34-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1939();
  (* rt_role = "connection", rt_spec = "connection_1940", rt_order = 1940, rt_name = "inter-group-34-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1940();
  (* rt_role = "connection", rt_spec = "connection_1941", rt_order = 1941, rt_name = "inter-group-34-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1941();
  (* rt_role = "connection", rt_spec = "connection_1942", rt_order = 1942, rt_name = "inter-group-34-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1942();
  (* rt_role = "connection", rt_spec = "connection_1943", rt_order = 1943, rt_name = "inter-group-34-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1943();
  (* rt_role = "connection", rt_spec = "connection_1944", rt_order = 1944, rt_name = "inter-group-34-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1944();
  (* rt_role = "connection", rt_spec = "connection_1945", rt_order = 1945, rt_name = "inter-group-34-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1945();
  (* rt_role = "connection", rt_spec = "connection_1946", rt_order = 1946, rt_name = "inter-group-34-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1946();
  (* rt_role = "connection", rt_spec = "connection_1947", rt_order = 1947, rt_name = "inter-group-34-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1947();
  (* rt_role = "connection", rt_spec = "connection_1948", rt_order = 1948, rt_name = "inter-group-34-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1948();
  (* rt_role = "connection", rt_spec = "connection_1949", rt_order = 1949, rt_name = "inter-group-34-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1949();
  (* rt_role = "connection", rt_spec = "connection_1950", rt_order = 1950, rt_name = "inter-group-34-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1950();
  (* rt_role = "connection", rt_spec = "connection_1951", rt_order = 1951, rt_name = "inter-group-34-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1951();
  (* rt_role = "connection", rt_spec = "connection_1952", rt_order = 1952, rt_name = "inter-group-34-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1952();
  (* rt_role = "connection", rt_spec = "connection_1953", rt_order = 1953, rt_name = "inter-group-34-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1953();
  (* rt_role = "connection", rt_spec = "connection_1954", rt_order = 1954, rt_name = "inter-group-34-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1954();
  (* rt_role = "connection", rt_spec = "connection_1955", rt_order = 1955, rt_name = "inter-group-34-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1955();
  (* rt_role = "connection", rt_spec = "connection_1956", rt_order = 1956, rt_name = "inter-group-34-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1956();
  (* rt_role = "connection", rt_spec = "connection_1957", rt_order = 1957, rt_name = "inter-group-34-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1957();
  (* rt_role = "connection", rt_spec = "connection_1958", rt_order = 1958, rt_name = "inter-group-34-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1958();
  (* rt_role = "connection", rt_spec = "connection_1959", rt_order = 1959, rt_name = "inter-group-34-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1959();
  (* rt_role = "connection", rt_spec = "connection_1960", rt_order = 1960, rt_name = "inter-group-34-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_34/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1960();
  (* rt_role = "connection", rt_spec = "connection_1961", rt_order = 1961, rt_name = "inter-group-35-36", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1961();
  (* rt_role = "connection", rt_spec = "connection_1962", rt_order = 1962, rt_name = "inter-group-35-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1962();
  (* rt_role = "connection", rt_spec = "connection_1963", rt_order = 1963, rt_name = "inter-group-35-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1963();
  (* rt_role = "connection", rt_spec = "connection_1964", rt_order = 1964, rt_name = "inter-group-35-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1964();
  (* rt_role = "connection", rt_spec = "connection_1965", rt_order = 1965, rt_name = "inter-group-35-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1965();
  (* rt_role = "connection", rt_spec = "connection_1966", rt_order = 1966, rt_name = "inter-group-35-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1966();
  (* rt_role = "connection", rt_spec = "connection_1967", rt_order = 1967, rt_name = "inter-group-35-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1967();
  (* rt_role = "connection", rt_spec = "connection_1968", rt_order = 1968, rt_name = "inter-group-35-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1968();
  (* rt_role = "connection", rt_spec = "connection_1969", rt_order = 1969, rt_name = "inter-group-35-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1969();
  (* rt_role = "connection", rt_spec = "connection_1970", rt_order = 1970, rt_name = "inter-group-35-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1970();
  (* rt_role = "connection", rt_spec = "connection_1971", rt_order = 1971, rt_name = "inter-group-35-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1971();
  (* rt_role = "connection", rt_spec = "connection_1972", rt_order = 1972, rt_name = "inter-group-35-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1972();
  (* rt_role = "connection", rt_spec = "connection_1973", rt_order = 1973, rt_name = "inter-group-35-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1973();
  (* rt_role = "connection", rt_spec = "connection_1974", rt_order = 1974, rt_name = "inter-group-35-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1974();
  (* rt_role = "connection", rt_spec = "connection_1975", rt_order = 1975, rt_name = "inter-group-35-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1975();
  (* rt_role = "connection", rt_spec = "connection_1976", rt_order = 1976, rt_name = "inter-group-35-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1976();
  (* rt_role = "connection", rt_spec = "connection_1977", rt_order = 1977, rt_name = "inter-group-35-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1977();
  (* rt_role = "connection", rt_spec = "connection_1978", rt_order = 1978, rt_name = "inter-group-35-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1978();
  (* rt_role = "connection", rt_spec = "connection_1979", rt_order = 1979, rt_name = "inter-group-35-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1979();
  (* rt_role = "connection", rt_spec = "connection_1980", rt_order = 1980, rt_name = "inter-group-35-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1980();
  (* rt_role = "connection", rt_spec = "connection_1981", rt_order = 1981, rt_name = "inter-group-35-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1981();
  (* rt_role = "connection", rt_spec = "connection_1982", rt_order = 1982, rt_name = "inter-group-35-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1982();
  (* rt_role = "connection", rt_spec = "connection_1983", rt_order = 1983, rt_name = "inter-group-35-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1983();
  (* rt_role = "connection", rt_spec = "connection_1984", rt_order = 1984, rt_name = "inter-group-35-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1984();
  (* rt_role = "connection", rt_spec = "connection_1985", rt_order = 1985, rt_name = "inter-group-35-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1985();
  (* rt_role = "connection", rt_spec = "connection_1986", rt_order = 1986, rt_name = "inter-group-35-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1986();
  (* rt_role = "connection", rt_spec = "connection_1987", rt_order = 1987, rt_name = "inter-group-35-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1987();
  (* rt_role = "connection", rt_spec = "connection_1988", rt_order = 1988, rt_name = "inter-group-35-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1988();
  (* rt_role = "connection", rt_spec = "connection_1989", rt_order = 1989, rt_name = "inter-group-35-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1989();
  (* rt_role = "connection", rt_spec = "connection_1990", rt_order = 1990, rt_name = "inter-group-35-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1990();
  (* rt_role = "connection", rt_spec = "connection_1991", rt_order = 1991, rt_name = "inter-group-35-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1991();
  (* rt_role = "connection", rt_spec = "connection_1992", rt_order = 1992, rt_name = "inter-group-35-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1992();
  (* rt_role = "connection", rt_spec = "connection_1993", rt_order = 1993, rt_name = "inter-group-35-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1993();
  (* rt_role = "connection", rt_spec = "connection_1994", rt_order = 1994, rt_name = "inter-group-35-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1994();
  (* rt_role = "connection", rt_spec = "connection_1995", rt_order = 1995, rt_name = "inter-group-35-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1995();
  (* rt_role = "connection", rt_spec = "connection_1996", rt_order = 1996, rt_name = "inter-group-35-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1996();
  (* rt_role = "connection", rt_spec = "connection_1997", rt_order = 1997, rt_name = "inter-group-35-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1997();
  (* rt_role = "connection", rt_spec = "connection_1998", rt_order = 1998, rt_name = "inter-group-35-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_35/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1998();
  (* rt_role = "connection", rt_spec = "connection_1999", rt_order = 1999, rt_name = "inter-group-36-37", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1999();
  (* rt_role = "connection", rt_spec = "connection_2000", rt_order = 2000, rt_name = "inter-group-36-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2000();
  (* rt_role = "connection", rt_spec = "connection_2001", rt_order = 2001, rt_name = "inter-group-36-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2001();
  (* rt_role = "connection", rt_spec = "connection_2002", rt_order = 2002, rt_name = "inter-group-36-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2002();
  (* rt_role = "connection", rt_spec = "connection_2003", rt_order = 2003, rt_name = "inter-group-36-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2003();
  (* rt_role = "connection", rt_spec = "connection_2004", rt_order = 2004, rt_name = "inter-group-36-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2004();
  (* rt_role = "connection", rt_spec = "connection_2005", rt_order = 2005, rt_name = "inter-group-36-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2005();
  (* rt_role = "connection", rt_spec = "connection_2006", rt_order = 2006, rt_name = "inter-group-36-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2006();
  (* rt_role = "connection", rt_spec = "connection_2007", rt_order = 2007, rt_name = "inter-group-36-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2007();
  (* rt_role = "connection", rt_spec = "connection_2008", rt_order = 2008, rt_name = "inter-group-36-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2008();
  (* rt_role = "connection", rt_spec = "connection_2009", rt_order = 2009, rt_name = "inter-group-36-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2009();
  (* rt_role = "connection", rt_spec = "connection_2010", rt_order = 2010, rt_name = "inter-group-36-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2010();
  (* rt_role = "connection", rt_spec = "connection_2011", rt_order = 2011, rt_name = "inter-group-36-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2011();
  (* rt_role = "connection", rt_spec = "connection_2012", rt_order = 2012, rt_name = "inter-group-36-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2012();
  (* rt_role = "connection", rt_spec = "connection_2013", rt_order = 2013, rt_name = "inter-group-36-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2013();
  (* rt_role = "connection", rt_spec = "connection_2014", rt_order = 2014, rt_name = "inter-group-36-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2014();
  (* rt_role = "connection", rt_spec = "connection_2015", rt_order = 2015, rt_name = "inter-group-36-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2015();
  (* rt_role = "connection", rt_spec = "connection_2016", rt_order = 2016, rt_name = "inter-group-36-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2016();
  (* rt_role = "connection", rt_spec = "connection_2017", rt_order = 2017, rt_name = "inter-group-36-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2017();
  (* rt_role = "connection", rt_spec = "connection_2018", rt_order = 2018, rt_name = "inter-group-36-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2018();
  (* rt_role = "connection", rt_spec = "connection_2019", rt_order = 2019, rt_name = "inter-group-36-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2019();
  (* rt_role = "connection", rt_spec = "connection_2020", rt_order = 2020, rt_name = "inter-group-36-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2020();
  (* rt_role = "connection", rt_spec = "connection_2021", rt_order = 2021, rt_name = "inter-group-36-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2021();
  (* rt_role = "connection", rt_spec = "connection_2022", rt_order = 2022, rt_name = "inter-group-36-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2022();
  (* rt_role = "connection", rt_spec = "connection_2023", rt_order = 2023, rt_name = "inter-group-36-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2023();
  (* rt_role = "connection", rt_spec = "connection_2024", rt_order = 2024, rt_name = "inter-group-36-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2024();
  (* rt_role = "connection", rt_spec = "connection_2025", rt_order = 2025, rt_name = "inter-group-36-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2025();
  (* rt_role = "connection", rt_spec = "connection_2026", rt_order = 2026, rt_name = "inter-group-36-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2026();
  (* rt_role = "connection", rt_spec = "connection_2027", rt_order = 2027, rt_name = "inter-group-36-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2027();
  (* rt_role = "connection", rt_spec = "connection_2028", rt_order = 2028, rt_name = "inter-group-36-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2028();
  (* rt_role = "connection", rt_spec = "connection_2029", rt_order = 2029, rt_name = "inter-group-36-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2029();
  (* rt_role = "connection", rt_spec = "connection_2030", rt_order = 2030, rt_name = "inter-group-36-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2030();
  (* rt_role = "connection", rt_spec = "connection_2031", rt_order = 2031, rt_name = "inter-group-36-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2031();
  (* rt_role = "connection", rt_spec = "connection_2032", rt_order = 2032, rt_name = "inter-group-36-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2032();
  (* rt_role = "connection", rt_spec = "connection_2033", rt_order = 2033, rt_name = "inter-group-36-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2033();
  (* rt_role = "connection", rt_spec = "connection_2034", rt_order = 2034, rt_name = "inter-group-36-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2034();
  (* rt_role = "connection", rt_spec = "connection_2035", rt_order = 2035, rt_name = "inter-group-36-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_36/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2035();
  (* rt_role = "connection", rt_spec = "connection_2036", rt_order = 2036, rt_name = "inter-group-37-38", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2036();
  (* rt_role = "connection", rt_spec = "connection_2037", rt_order = 2037, rt_name = "inter-group-37-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2037();
  (* rt_role = "connection", rt_spec = "connection_2038", rt_order = 2038, rt_name = "inter-group-37-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2038();
  (* rt_role = "connection", rt_spec = "connection_2039", rt_order = 2039, rt_name = "inter-group-37-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2039();
  (* rt_role = "connection", rt_spec = "connection_2040", rt_order = 2040, rt_name = "inter-group-37-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2040();
  (* rt_role = "connection", rt_spec = "connection_2041", rt_order = 2041, rt_name = "inter-group-37-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2041();
  (* rt_role = "connection", rt_spec = "connection_2042", rt_order = 2042, rt_name = "inter-group-37-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2042();
  (* rt_role = "connection", rt_spec = "connection_2043", rt_order = 2043, rt_name = "inter-group-37-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2043();
  (* rt_role = "connection", rt_spec = "connection_2044", rt_order = 2044, rt_name = "inter-group-37-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2044();
  (* rt_role = "connection", rt_spec = "connection_2045", rt_order = 2045, rt_name = "inter-group-37-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2045();
  (* rt_role = "connection", rt_spec = "connection_2046", rt_order = 2046, rt_name = "inter-group-37-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2046();
  (* rt_role = "connection", rt_spec = "connection_2047", rt_order = 2047, rt_name = "inter-group-37-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2047();
  (* rt_role = "connection", rt_spec = "connection_2048", rt_order = 2048, rt_name = "inter-group-37-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2048();
  (* rt_role = "connection", rt_spec = "connection_2049", rt_order = 2049, rt_name = "inter-group-37-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2049();
  (* rt_role = "connection", rt_spec = "connection_2050", rt_order = 2050, rt_name = "inter-group-37-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2050();
  (* rt_role = "connection", rt_spec = "connection_2051", rt_order = 2051, rt_name = "inter-group-37-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2051();
  (* rt_role = "connection", rt_spec = "connection_2052", rt_order = 2052, rt_name = "inter-group-37-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2052();
  (* rt_role = "connection", rt_spec = "connection_2053", rt_order = 2053, rt_name = "inter-group-37-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2053();
  (* rt_role = "connection", rt_spec = "connection_2054", rt_order = 2054, rt_name = "inter-group-37-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2054();
  (* rt_role = "connection", rt_spec = "connection_2055", rt_order = 2055, rt_name = "inter-group-37-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2055();
  (* rt_role = "connection", rt_spec = "connection_2056", rt_order = 2056, rt_name = "inter-group-37-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2056();
  (* rt_role = "connection", rt_spec = "connection_2057", rt_order = 2057, rt_name = "inter-group-37-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2057();
  (* rt_role = "connection", rt_spec = "connection_2058", rt_order = 2058, rt_name = "inter-group-37-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2058();
  (* rt_role = "connection", rt_spec = "connection_2059", rt_order = 2059, rt_name = "inter-group-37-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2059();
  (* rt_role = "connection", rt_spec = "connection_2060", rt_order = 2060, rt_name = "inter-group-37-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2060();
  (* rt_role = "connection", rt_spec = "connection_2061", rt_order = 2061, rt_name = "inter-group-37-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2061();
  (* rt_role = "connection", rt_spec = "connection_2062", rt_order = 2062, rt_name = "inter-group-37-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2062();
  (* rt_role = "connection", rt_spec = "connection_2063", rt_order = 2063, rt_name = "inter-group-37-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2063();
  (* rt_role = "connection", rt_spec = "connection_2064", rt_order = 2064, rt_name = "inter-group-37-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2064();
  (* rt_role = "connection", rt_spec = "connection_2065", rt_order = 2065, rt_name = "inter-group-37-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2065();
  (* rt_role = "connection", rt_spec = "connection_2066", rt_order = 2066, rt_name = "inter-group-37-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2066();
  (* rt_role = "connection", rt_spec = "connection_2067", rt_order = 2067, rt_name = "inter-group-37-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2067();
  (* rt_role = "connection", rt_spec = "connection_2068", rt_order = 2068, rt_name = "inter-group-37-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2068();
  (* rt_role = "connection", rt_spec = "connection_2069", rt_order = 2069, rt_name = "inter-group-37-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2069();
  (* rt_role = "connection", rt_spec = "connection_2070", rt_order = 2070, rt_name = "inter-group-37-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2070();
  (* rt_role = "connection", rt_spec = "connection_2071", rt_order = 2071, rt_name = "inter-group-37-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_37/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2071();
  (* rt_role = "connection", rt_spec = "connection_2072", rt_order = 2072, rt_name = "inter-group-38-39", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2072();
  (* rt_role = "connection", rt_spec = "connection_2073", rt_order = 2073, rt_name = "inter-group-38-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2073();
  (* rt_role = "connection", rt_spec = "connection_2074", rt_order = 2074, rt_name = "inter-group-38-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2074();
  (* rt_role = "connection", rt_spec = "connection_2075", rt_order = 2075, rt_name = "inter-group-38-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2075();
  (* rt_role = "connection", rt_spec = "connection_2076", rt_order = 2076, rt_name = "inter-group-38-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2076();
  (* rt_role = "connection", rt_spec = "connection_2077", rt_order = 2077, rt_name = "inter-group-38-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2077();
  (* rt_role = "connection", rt_spec = "connection_2078", rt_order = 2078, rt_name = "inter-group-38-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2078();
  (* rt_role = "connection", rt_spec = "connection_2079", rt_order = 2079, rt_name = "inter-group-38-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2079();
  (* rt_role = "connection", rt_spec = "connection_2080", rt_order = 2080, rt_name = "inter-group-38-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2080();
  (* rt_role = "connection", rt_spec = "connection_2081", rt_order = 2081, rt_name = "inter-group-38-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2081();
  (* rt_role = "connection", rt_spec = "connection_2082", rt_order = 2082, rt_name = "inter-group-38-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2082();
  (* rt_role = "connection", rt_spec = "connection_2083", rt_order = 2083, rt_name = "inter-group-38-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2083();
  (* rt_role = "connection", rt_spec = "connection_2084", rt_order = 2084, rt_name = "inter-group-38-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2084();
  (* rt_role = "connection", rt_spec = "connection_2085", rt_order = 2085, rt_name = "inter-group-38-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2085();
  (* rt_role = "connection", rt_spec = "connection_2086", rt_order = 2086, rt_name = "inter-group-38-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2086();
  (* rt_role = "connection", rt_spec = "connection_2087", rt_order = 2087, rt_name = "inter-group-38-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2087();
  (* rt_role = "connection", rt_spec = "connection_2088", rt_order = 2088, rt_name = "inter-group-38-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2088();
  (* rt_role = "connection", rt_spec = "connection_2089", rt_order = 2089, rt_name = "inter-group-38-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2089();
  (* rt_role = "connection", rt_spec = "connection_2090", rt_order = 2090, rt_name = "inter-group-38-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2090();
  (* rt_role = "connection", rt_spec = "connection_2091", rt_order = 2091, rt_name = "inter-group-38-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2091();
  (* rt_role = "connection", rt_spec = "connection_2092", rt_order = 2092, rt_name = "inter-group-38-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2092();
  (* rt_role = "connection", rt_spec = "connection_2093", rt_order = 2093, rt_name = "inter-group-38-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2093();
  (* rt_role = "connection", rt_spec = "connection_2094", rt_order = 2094, rt_name = "inter-group-38-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2094();
  (* rt_role = "connection", rt_spec = "connection_2095", rt_order = 2095, rt_name = "inter-group-38-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2095();
  (* rt_role = "connection", rt_spec = "connection_2096", rt_order = 2096, rt_name = "inter-group-38-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2096();
  (* rt_role = "connection", rt_spec = "connection_2097", rt_order = 2097, rt_name = "inter-group-38-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2097();
  (* rt_role = "connection", rt_spec = "connection_2098", rt_order = 2098, rt_name = "inter-group-38-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2098();
  (* rt_role = "connection", rt_spec = "connection_2099", rt_order = 2099, rt_name = "inter-group-38-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2099();
  (* rt_role = "connection", rt_spec = "connection_2100", rt_order = 2100, rt_name = "inter-group-38-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2100();
  (* rt_role = "connection", rt_spec = "connection_2101", rt_order = 2101, rt_name = "inter-group-38-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2101();
  (* rt_role = "connection", rt_spec = "connection_2102", rt_order = 2102, rt_name = "inter-group-38-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2102();
  (* rt_role = "connection", rt_spec = "connection_2103", rt_order = 2103, rt_name = "inter-group-38-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2103();
  (* rt_role = "connection", rt_spec = "connection_2104", rt_order = 2104, rt_name = "inter-group-38-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2104();
  (* rt_role = "connection", rt_spec = "connection_2105", rt_order = 2105, rt_name = "inter-group-38-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2105();
  (* rt_role = "connection", rt_spec = "connection_2106", rt_order = 2106, rt_name = "inter-group-38-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_38/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2106();
  (* rt_role = "connection", rt_spec = "connection_2107", rt_order = 2107, rt_name = "inter-group-39-40", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2107();
  (* rt_role = "connection", rt_spec = "connection_2108", rt_order = 2108, rt_name = "inter-group-39-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2108();
  (* rt_role = "connection", rt_spec = "connection_2109", rt_order = 2109, rt_name = "inter-group-39-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2109();
  (* rt_role = "connection", rt_spec = "connection_2110", rt_order = 2110, rt_name = "inter-group-39-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2110();
  (* rt_role = "connection", rt_spec = "connection_2111", rt_order = 2111, rt_name = "inter-group-39-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2111();
  (* rt_role = "connection", rt_spec = "connection_2112", rt_order = 2112, rt_name = "inter-group-39-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2112();
  (* rt_role = "connection", rt_spec = "connection_2113", rt_order = 2113, rt_name = "inter-group-39-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2113();
  (* rt_role = "connection", rt_spec = "connection_2114", rt_order = 2114, rt_name = "inter-group-39-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2114();
  (* rt_role = "connection", rt_spec = "connection_2115", rt_order = 2115, rt_name = "inter-group-39-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2115();
  (* rt_role = "connection", rt_spec = "connection_2116", rt_order = 2116, rt_name = "inter-group-39-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2116();
  (* rt_role = "connection", rt_spec = "connection_2117", rt_order = 2117, rt_name = "inter-group-39-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2117();
  (* rt_role = "connection", rt_spec = "connection_2118", rt_order = 2118, rt_name = "inter-group-39-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2118();
  (* rt_role = "connection", rt_spec = "connection_2119", rt_order = 2119, rt_name = "inter-group-39-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2119();
  (* rt_role = "connection", rt_spec = "connection_2120", rt_order = 2120, rt_name = "inter-group-39-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2120();
  (* rt_role = "connection", rt_spec = "connection_2121", rt_order = 2121, rt_name = "inter-group-39-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2121();
  (* rt_role = "connection", rt_spec = "connection_2122", rt_order = 2122, rt_name = "inter-group-39-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2122();
  (* rt_role = "connection", rt_spec = "connection_2123", rt_order = 2123, rt_name = "inter-group-39-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2123();
  (* rt_role = "connection", rt_spec = "connection_2124", rt_order = 2124, rt_name = "inter-group-39-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2124();
  (* rt_role = "connection", rt_spec = "connection_2125", rt_order = 2125, rt_name = "inter-group-39-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2125();
  (* rt_role = "connection", rt_spec = "connection_2126", rt_order = 2126, rt_name = "inter-group-39-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2126();
  (* rt_role = "connection", rt_spec = "connection_2127", rt_order = 2127, rt_name = "inter-group-39-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2127();
  (* rt_role = "connection", rt_spec = "connection_2128", rt_order = 2128, rt_name = "inter-group-39-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2128();
  (* rt_role = "connection", rt_spec = "connection_2129", rt_order = 2129, rt_name = "inter-group-39-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2129();
  (* rt_role = "connection", rt_spec = "connection_2130", rt_order = 2130, rt_name = "inter-group-39-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2130();
  (* rt_role = "connection", rt_spec = "connection_2131", rt_order = 2131, rt_name = "inter-group-39-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2131();
  (* rt_role = "connection", rt_spec = "connection_2132", rt_order = 2132, rt_name = "inter-group-39-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2132();
  (* rt_role = "connection", rt_spec = "connection_2133", rt_order = 2133, rt_name = "inter-group-39-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2133();
  (* rt_role = "connection", rt_spec = "connection_2134", rt_order = 2134, rt_name = "inter-group-39-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2134();
  (* rt_role = "connection", rt_spec = "connection_2135", rt_order = 2135, rt_name = "inter-group-39-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2135();
  (* rt_role = "connection", rt_spec = "connection_2136", rt_order = 2136, rt_name = "inter-group-39-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2136();
  (* rt_role = "connection", rt_spec = "connection_2137", rt_order = 2137, rt_name = "inter-group-39-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2137();
  (* rt_role = "connection", rt_spec = "connection_2138", rt_order = 2138, rt_name = "inter-group-39-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2138();
  (* rt_role = "connection", rt_spec = "connection_2139", rt_order = 2139, rt_name = "inter-group-39-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2139();
  (* rt_role = "connection", rt_spec = "connection_2140", rt_order = 2140, rt_name = "inter-group-39-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_39/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2140();
  (* rt_role = "connection", rt_spec = "connection_2141", rt_order = 2141, rt_name = "inter-group-40-41", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2141();
  (* rt_role = "connection", rt_spec = "connection_2142", rt_order = 2142, rt_name = "inter-group-40-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2142();
  (* rt_role = "connection", rt_spec = "connection_2143", rt_order = 2143, rt_name = "inter-group-40-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2143();
  (* rt_role = "connection", rt_spec = "connection_2144", rt_order = 2144, rt_name = "inter-group-40-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2144();
  (* rt_role = "connection", rt_spec = "connection_2145", rt_order = 2145, rt_name = "inter-group-40-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2145();
  (* rt_role = "connection", rt_spec = "connection_2146", rt_order = 2146, rt_name = "inter-group-40-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2146();
  (* rt_role = "connection", rt_spec = "connection_2147", rt_order = 2147, rt_name = "inter-group-40-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2147();
  (* rt_role = "connection", rt_spec = "connection_2148", rt_order = 2148, rt_name = "inter-group-40-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2148();
  (* rt_role = "connection", rt_spec = "connection_2149", rt_order = 2149, rt_name = "inter-group-40-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2149();
  (* rt_role = "connection", rt_spec = "connection_2150", rt_order = 2150, rt_name = "inter-group-40-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2150();
  (* rt_role = "connection", rt_spec = "connection_2151", rt_order = 2151, rt_name = "inter-group-40-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2151();
  (* rt_role = "connection", rt_spec = "connection_2152", rt_order = 2152, rt_name = "inter-group-40-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2152();
  (* rt_role = "connection", rt_spec = "connection_2153", rt_order = 2153, rt_name = "inter-group-40-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2153();
  (* rt_role = "connection", rt_spec = "connection_2154", rt_order = 2154, rt_name = "inter-group-40-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2154();
  (* rt_role = "connection", rt_spec = "connection_2155", rt_order = 2155, rt_name = "inter-group-40-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2155();
  (* rt_role = "connection", rt_spec = "connection_2156", rt_order = 2156, rt_name = "inter-group-40-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2156();
  (* rt_role = "connection", rt_spec = "connection_2157", rt_order = 2157, rt_name = "inter-group-40-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2157();
  (* rt_role = "connection", rt_spec = "connection_2158", rt_order = 2158, rt_name = "inter-group-40-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2158();
  (* rt_role = "connection", rt_spec = "connection_2159", rt_order = 2159, rt_name = "inter-group-40-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2159();
  (* rt_role = "connection", rt_spec = "connection_2160", rt_order = 2160, rt_name = "inter-group-40-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2160();
  (* rt_role = "connection", rt_spec = "connection_2161", rt_order = 2161, rt_name = "inter-group-40-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2161();
  (* rt_role = "connection", rt_spec = "connection_2162", rt_order = 2162, rt_name = "inter-group-40-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2162();
  (* rt_role = "connection", rt_spec = "connection_2163", rt_order = 2163, rt_name = "inter-group-40-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2163();
  (* rt_role = "connection", rt_spec = "connection_2164", rt_order = 2164, rt_name = "inter-group-40-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2164();
  (* rt_role = "connection", rt_spec = "connection_2165", rt_order = 2165, rt_name = "inter-group-40-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2165();
  (* rt_role = "connection", rt_spec = "connection_2166", rt_order = 2166, rt_name = "inter-group-40-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2166();
  (* rt_role = "connection", rt_spec = "connection_2167", rt_order = 2167, rt_name = "inter-group-40-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2167();
  (* rt_role = "connection", rt_spec = "connection_2168", rt_order = 2168, rt_name = "inter-group-40-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2168();
  (* rt_role = "connection", rt_spec = "connection_2169", rt_order = 2169, rt_name = "inter-group-40-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2169();
  (* rt_role = "connection", rt_spec = "connection_2170", rt_order = 2170, rt_name = "inter-group-40-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2170();
  (* rt_role = "connection", rt_spec = "connection_2171", rt_order = 2171, rt_name = "inter-group-40-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2171();
  (* rt_role = "connection", rt_spec = "connection_2172", rt_order = 2172, rt_name = "inter-group-40-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2172();
  (* rt_role = "connection", rt_spec = "connection_2173", rt_order = 2173, rt_name = "inter-group-40-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_40/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2173();
  (* rt_role = "connection", rt_spec = "connection_2174", rt_order = 2174, rt_name = "inter-group-41-42", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2174();
  (* rt_role = "connection", rt_spec = "connection_2175", rt_order = 2175, rt_name = "inter-group-41-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2175();
  (* rt_role = "connection", rt_spec = "connection_2176", rt_order = 2176, rt_name = "inter-group-41-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2176();
  (* rt_role = "connection", rt_spec = "connection_2177", rt_order = 2177, rt_name = "inter-group-41-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2177();
  (* rt_role = "connection", rt_spec = "connection_2178", rt_order = 2178, rt_name = "inter-group-41-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2178();
  (* rt_role = "connection", rt_spec = "connection_2179", rt_order = 2179, rt_name = "inter-group-41-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2179();
  (* rt_role = "connection", rt_spec = "connection_2180", rt_order = 2180, rt_name = "inter-group-41-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2180();
  (* rt_role = "connection", rt_spec = "connection_2181", rt_order = 2181, rt_name = "inter-group-41-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2181();
  (* rt_role = "connection", rt_spec = "connection_2182", rt_order = 2182, rt_name = "inter-group-41-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2182();
  (* rt_role = "connection", rt_spec = "connection_2183", rt_order = 2183, rt_name = "inter-group-41-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2183();
  (* rt_role = "connection", rt_spec = "connection_2184", rt_order = 2184, rt_name = "inter-group-41-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2184();
  (* rt_role = "connection", rt_spec = "connection_2185", rt_order = 2185, rt_name = "inter-group-41-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2185();
  (* rt_role = "connection", rt_spec = "connection_2186", rt_order = 2186, rt_name = "inter-group-41-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2186();
  (* rt_role = "connection", rt_spec = "connection_2187", rt_order = 2187, rt_name = "inter-group-41-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2187();
  (* rt_role = "connection", rt_spec = "connection_2188", rt_order = 2188, rt_name = "inter-group-41-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2188();
  (* rt_role = "connection", rt_spec = "connection_2189", rt_order = 2189, rt_name = "inter-group-41-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2189();
  (* rt_role = "connection", rt_spec = "connection_2190", rt_order = 2190, rt_name = "inter-group-41-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2190();
  (* rt_role = "connection", rt_spec = "connection_2191", rt_order = 2191, rt_name = "inter-group-41-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2191();
  (* rt_role = "connection", rt_spec = "connection_2192", rt_order = 2192, rt_name = "inter-group-41-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2192();
  (* rt_role = "connection", rt_spec = "connection_2193", rt_order = 2193, rt_name = "inter-group-41-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2193();
  (* rt_role = "connection", rt_spec = "connection_2194", rt_order = 2194, rt_name = "inter-group-41-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2194();
  (* rt_role = "connection", rt_spec = "connection_2195", rt_order = 2195, rt_name = "inter-group-41-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2195();
  (* rt_role = "connection", rt_spec = "connection_2196", rt_order = 2196, rt_name = "inter-group-41-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2196();
  (* rt_role = "connection", rt_spec = "connection_2197", rt_order = 2197, rt_name = "inter-group-41-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2197();
  (* rt_role = "connection", rt_spec = "connection_2198", rt_order = 2198, rt_name = "inter-group-41-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2198();
  (* rt_role = "connection", rt_spec = "connection_2199", rt_order = 2199, rt_name = "inter-group-41-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2199();
  (* rt_role = "connection", rt_spec = "connection_2200", rt_order = 2200, rt_name = "inter-group-41-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2200();
  (* rt_role = "connection", rt_spec = "connection_2201", rt_order = 2201, rt_name = "inter-group-41-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2201();
  (* rt_role = "connection", rt_spec = "connection_2202", rt_order = 2202, rt_name = "inter-group-41-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2202();
  (* rt_role = "connection", rt_spec = "connection_2203", rt_order = 2203, rt_name = "inter-group-41-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2203();
  (* rt_role = "connection", rt_spec = "connection_2204", rt_order = 2204, rt_name = "inter-group-41-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2204();
  (* rt_role = "connection", rt_spec = "connection_2205", rt_order = 2205, rt_name = "inter-group-41-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_41/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2205();
  (* rt_role = "connection", rt_spec = "connection_2206", rt_order = 2206, rt_name = "inter-group-42-43", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2206();
  (* rt_role = "connection", rt_spec = "connection_2207", rt_order = 2207, rt_name = "inter-group-42-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2207();
  (* rt_role = "connection", rt_spec = "connection_2208", rt_order = 2208, rt_name = "inter-group-42-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2208();
  (* rt_role = "connection", rt_spec = "connection_2209", rt_order = 2209, rt_name = "inter-group-42-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2209();
  (* rt_role = "connection", rt_spec = "connection_2210", rt_order = 2210, rt_name = "inter-group-42-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2210();
  (* rt_role = "connection", rt_spec = "connection_2211", rt_order = 2211, rt_name = "inter-group-42-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2211();
  (* rt_role = "connection", rt_spec = "connection_2212", rt_order = 2212, rt_name = "inter-group-42-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2212();
  (* rt_role = "connection", rt_spec = "connection_2213", rt_order = 2213, rt_name = "inter-group-42-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2213();
  (* rt_role = "connection", rt_spec = "connection_2214", rt_order = 2214, rt_name = "inter-group-42-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2214();
  (* rt_role = "connection", rt_spec = "connection_2215", rt_order = 2215, rt_name = "inter-group-42-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2215();
  (* rt_role = "connection", rt_spec = "connection_2216", rt_order = 2216, rt_name = "inter-group-42-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2216();
  (* rt_role = "connection", rt_spec = "connection_2217", rt_order = 2217, rt_name = "inter-group-42-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2217();
  (* rt_role = "connection", rt_spec = "connection_2218", rt_order = 2218, rt_name = "inter-group-42-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2218();
  (* rt_role = "connection", rt_spec = "connection_2219", rt_order = 2219, rt_name = "inter-group-42-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2219();
  (* rt_role = "connection", rt_spec = "connection_2220", rt_order = 2220, rt_name = "inter-group-42-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2220();
  (* rt_role = "connection", rt_spec = "connection_2221", rt_order = 2221, rt_name = "inter-group-42-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2221();
  (* rt_role = "connection", rt_spec = "connection_2222", rt_order = 2222, rt_name = "inter-group-42-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2222();
  (* rt_role = "connection", rt_spec = "connection_2223", rt_order = 2223, rt_name = "inter-group-42-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2223();
  (* rt_role = "connection", rt_spec = "connection_2224", rt_order = 2224, rt_name = "inter-group-42-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2224();
  (* rt_role = "connection", rt_spec = "connection_2225", rt_order = 2225, rt_name = "inter-group-42-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2225();
  (* rt_role = "connection", rt_spec = "connection_2226", rt_order = 2226, rt_name = "inter-group-42-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2226();
  (* rt_role = "connection", rt_spec = "connection_2227", rt_order = 2227, rt_name = "inter-group-42-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2227();
  (* rt_role = "connection", rt_spec = "connection_2228", rt_order = 2228, rt_name = "inter-group-42-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2228();
  (* rt_role = "connection", rt_spec = "connection_2229", rt_order = 2229, rt_name = "inter-group-42-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2229();
  (* rt_role = "connection", rt_spec = "connection_2230", rt_order = 2230, rt_name = "inter-group-42-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2230();
  (* rt_role = "connection", rt_spec = "connection_2231", rt_order = 2231, rt_name = "inter-group-42-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2231();
  (* rt_role = "connection", rt_spec = "connection_2232", rt_order = 2232, rt_name = "inter-group-42-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2232();
  (* rt_role = "connection", rt_spec = "connection_2233", rt_order = 2233, rt_name = "inter-group-42-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2233();
  (* rt_role = "connection", rt_spec = "connection_2234", rt_order = 2234, rt_name = "inter-group-42-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2234();
  (* rt_role = "connection", rt_spec = "connection_2235", rt_order = 2235, rt_name = "inter-group-42-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2235();
  (* rt_role = "connection", rt_spec = "connection_2236", rt_order = 2236, rt_name = "inter-group-42-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_42/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2236();
  (* rt_role = "connection", rt_spec = "connection_2237", rt_order = 2237, rt_name = "inter-group-43-44", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2237();
  (* rt_role = "connection", rt_spec = "connection_2238", rt_order = 2238, rt_name = "inter-group-43-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2238();
  (* rt_role = "connection", rt_spec = "connection_2239", rt_order = 2239, rt_name = "inter-group-43-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2239();
  (* rt_role = "connection", rt_spec = "connection_2240", rt_order = 2240, rt_name = "inter-group-43-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2240();
  (* rt_role = "connection", rt_spec = "connection_2241", rt_order = 2241, rt_name = "inter-group-43-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2241();
  (* rt_role = "connection", rt_spec = "connection_2242", rt_order = 2242, rt_name = "inter-group-43-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2242();
  (* rt_role = "connection", rt_spec = "connection_2243", rt_order = 2243, rt_name = "inter-group-43-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2243();
  (* rt_role = "connection", rt_spec = "connection_2244", rt_order = 2244, rt_name = "inter-group-43-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2244();
  (* rt_role = "connection", rt_spec = "connection_2245", rt_order = 2245, rt_name = "inter-group-43-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2245();
  (* rt_role = "connection", rt_spec = "connection_2246", rt_order = 2246, rt_name = "inter-group-43-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2246();
  (* rt_role = "connection", rt_spec = "connection_2247", rt_order = 2247, rt_name = "inter-group-43-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2247();
  (* rt_role = "connection", rt_spec = "connection_2248", rt_order = 2248, rt_name = "inter-group-43-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2248();
  (* rt_role = "connection", rt_spec = "connection_2249", rt_order = 2249, rt_name = "inter-group-43-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2249();
  (* rt_role = "connection", rt_spec = "connection_2250", rt_order = 2250, rt_name = "inter-group-43-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2250();
  (* rt_role = "connection", rt_spec = "connection_2251", rt_order = 2251, rt_name = "inter-group-43-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2251();
  (* rt_role = "connection", rt_spec = "connection_2252", rt_order = 2252, rt_name = "inter-group-43-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2252();
  (* rt_role = "connection", rt_spec = "connection_2253", rt_order = 2253, rt_name = "inter-group-43-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2253();
  (* rt_role = "connection", rt_spec = "connection_2254", rt_order = 2254, rt_name = "inter-group-43-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2254();
  (* rt_role = "connection", rt_spec = "connection_2255", rt_order = 2255, rt_name = "inter-group-43-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2255();
  (* rt_role = "connection", rt_spec = "connection_2256", rt_order = 2256, rt_name = "inter-group-43-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2256();
  (* rt_role = "connection", rt_spec = "connection_2257", rt_order = 2257, rt_name = "inter-group-43-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2257();
  (* rt_role = "connection", rt_spec = "connection_2258", rt_order = 2258, rt_name = "inter-group-43-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2258();
  (* rt_role = "connection", rt_spec = "connection_2259", rt_order = 2259, rt_name = "inter-group-43-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2259();
  (* rt_role = "connection", rt_spec = "connection_2260", rt_order = 2260, rt_name = "inter-group-43-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2260();
  (* rt_role = "connection", rt_spec = "connection_2261", rt_order = 2261, rt_name = "inter-group-43-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2261();
  (* rt_role = "connection", rt_spec = "connection_2262", rt_order = 2262, rt_name = "inter-group-43-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2262();
  (* rt_role = "connection", rt_spec = "connection_2263", rt_order = 2263, rt_name = "inter-group-43-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2263();
  (* rt_role = "connection", rt_spec = "connection_2264", rt_order = 2264, rt_name = "inter-group-43-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2264();
  (* rt_role = "connection", rt_spec = "connection_2265", rt_order = 2265, rt_name = "inter-group-43-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2265();
  (* rt_role = "connection", rt_spec = "connection_2266", rt_order = 2266, rt_name = "inter-group-43-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_43/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2266();
  (* rt_role = "connection", rt_spec = "connection_2267", rt_order = 2267, rt_name = "inter-group-44-45", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2267();
  (* rt_role = "connection", rt_spec = "connection_2268", rt_order = 2268, rt_name = "inter-group-44-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2268();
  (* rt_role = "connection", rt_spec = "connection_2269", rt_order = 2269, rt_name = "inter-group-44-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2269();
  (* rt_role = "connection", rt_spec = "connection_2270", rt_order = 2270, rt_name = "inter-group-44-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2270();
  (* rt_role = "connection", rt_spec = "connection_2271", rt_order = 2271, rt_name = "inter-group-44-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2271();
  (* rt_role = "connection", rt_spec = "connection_2272", rt_order = 2272, rt_name = "inter-group-44-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2272();
  (* rt_role = "connection", rt_spec = "connection_2273", rt_order = 2273, rt_name = "inter-group-44-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2273();
  (* rt_role = "connection", rt_spec = "connection_2274", rt_order = 2274, rt_name = "inter-group-44-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2274();
  (* rt_role = "connection", rt_spec = "connection_2275", rt_order = 2275, rt_name = "inter-group-44-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2275();
  (* rt_role = "connection", rt_spec = "connection_2276", rt_order = 2276, rt_name = "inter-group-44-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2276();
  (* rt_role = "connection", rt_spec = "connection_2277", rt_order = 2277, rt_name = "inter-group-44-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2277();
  (* rt_role = "connection", rt_spec = "connection_2278", rt_order = 2278, rt_name = "inter-group-44-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2278();
  (* rt_role = "connection", rt_spec = "connection_2279", rt_order = 2279, rt_name = "inter-group-44-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2279();
  (* rt_role = "connection", rt_spec = "connection_2280", rt_order = 2280, rt_name = "inter-group-44-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2280();
  (* rt_role = "connection", rt_spec = "connection_2281", rt_order = 2281, rt_name = "inter-group-44-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2281();
  (* rt_role = "connection", rt_spec = "connection_2282", rt_order = 2282, rt_name = "inter-group-44-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2282();
  (* rt_role = "connection", rt_spec = "connection_2283", rt_order = 2283, rt_name = "inter-group-44-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2283();
  (* rt_role = "connection", rt_spec = "connection_2284", rt_order = 2284, rt_name = "inter-group-44-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2284();
  (* rt_role = "connection", rt_spec = "connection_2285", rt_order = 2285, rt_name = "inter-group-44-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2285();
  (* rt_role = "connection", rt_spec = "connection_2286", rt_order = 2286, rt_name = "inter-group-44-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2286();
  (* rt_role = "connection", rt_spec = "connection_2287", rt_order = 2287, rt_name = "inter-group-44-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2287();
  (* rt_role = "connection", rt_spec = "connection_2288", rt_order = 2288, rt_name = "inter-group-44-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2288();
  (* rt_role = "connection", rt_spec = "connection_2289", rt_order = 2289, rt_name = "inter-group-44-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2289();
  (* rt_role = "connection", rt_spec = "connection_2290", rt_order = 2290, rt_name = "inter-group-44-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2290();
  (* rt_role = "connection", rt_spec = "connection_2291", rt_order = 2291, rt_name = "inter-group-44-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2291();
  (* rt_role = "connection", rt_spec = "connection_2292", rt_order = 2292, rt_name = "inter-group-44-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2292();
  (* rt_role = "connection", rt_spec = "connection_2293", rt_order = 2293, rt_name = "inter-group-44-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2293();
  (* rt_role = "connection", rt_spec = "connection_2294", rt_order = 2294, rt_name = "inter-group-44-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2294();
  (* rt_role = "connection", rt_spec = "connection_2295", rt_order = 2295, rt_name = "inter-group-44-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_44/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2295();
  (* rt_role = "connection", rt_spec = "connection_2296", rt_order = 2296, rt_name = "inter-group-45-46", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2296();
  (* rt_role = "connection", rt_spec = "connection_2297", rt_order = 2297, rt_name = "inter-group-45-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2297();
  (* rt_role = "connection", rt_spec = "connection_2298", rt_order = 2298, rt_name = "inter-group-45-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2298();
  (* rt_role = "connection", rt_spec = "connection_2299", rt_order = 2299, rt_name = "inter-group-45-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2299();
  (* rt_role = "connection", rt_spec = "connection_2300", rt_order = 2300, rt_name = "inter-group-45-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2300();
  (* rt_role = "connection", rt_spec = "connection_2301", rt_order = 2301, rt_name = "inter-group-45-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2301();
  (* rt_role = "connection", rt_spec = "connection_2302", rt_order = 2302, rt_name = "inter-group-45-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2302();
  (* rt_role = "connection", rt_spec = "connection_2303", rt_order = 2303, rt_name = "inter-group-45-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2303();
  (* rt_role = "connection", rt_spec = "connection_2304", rt_order = 2304, rt_name = "inter-group-45-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2304();
  (* rt_role = "connection", rt_spec = "connection_2305", rt_order = 2305, rt_name = "inter-group-45-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2305();
  (* rt_role = "connection", rt_spec = "connection_2306", rt_order = 2306, rt_name = "inter-group-45-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2306();
  (* rt_role = "connection", rt_spec = "connection_2307", rt_order = 2307, rt_name = "inter-group-45-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2307();
  (* rt_role = "connection", rt_spec = "connection_2308", rt_order = 2308, rt_name = "inter-group-45-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2308();
  (* rt_role = "connection", rt_spec = "connection_2309", rt_order = 2309, rt_name = "inter-group-45-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2309();
  (* rt_role = "connection", rt_spec = "connection_2310", rt_order = 2310, rt_name = "inter-group-45-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2310();
  (* rt_role = "connection", rt_spec = "connection_2311", rt_order = 2311, rt_name = "inter-group-45-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2311();
  (* rt_role = "connection", rt_spec = "connection_2312", rt_order = 2312, rt_name = "inter-group-45-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2312();
  (* rt_role = "connection", rt_spec = "connection_2313", rt_order = 2313, rt_name = "inter-group-45-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2313();
  (* rt_role = "connection", rt_spec = "connection_2314", rt_order = 2314, rt_name = "inter-group-45-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2314();
  (* rt_role = "connection", rt_spec = "connection_2315", rt_order = 2315, rt_name = "inter-group-45-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2315();
  (* rt_role = "connection", rt_spec = "connection_2316", rt_order = 2316, rt_name = "inter-group-45-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2316();
  (* rt_role = "connection", rt_spec = "connection_2317", rt_order = 2317, rt_name = "inter-group-45-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2317();
  (* rt_role = "connection", rt_spec = "connection_2318", rt_order = 2318, rt_name = "inter-group-45-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2318();
  (* rt_role = "connection", rt_spec = "connection_2319", rt_order = 2319, rt_name = "inter-group-45-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2319();
  (* rt_role = "connection", rt_spec = "connection_2320", rt_order = 2320, rt_name = "inter-group-45-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2320();
  (* rt_role = "connection", rt_spec = "connection_2321", rt_order = 2321, rt_name = "inter-group-45-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2321();
  (* rt_role = "connection", rt_spec = "connection_2322", rt_order = 2322, rt_name = "inter-group-45-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2322();
  (* rt_role = "connection", rt_spec = "connection_2323", rt_order = 2323, rt_name = "inter-group-45-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_45/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2323();
  (* rt_role = "connection", rt_spec = "connection_2324", rt_order = 2324, rt_name = "inter-group-46-47", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2324();
  (* rt_role = "connection", rt_spec = "connection_2325", rt_order = 2325, rt_name = "inter-group-46-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2325();
  (* rt_role = "connection", rt_spec = "connection_2326", rt_order = 2326, rt_name = "inter-group-46-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2326();
  (* rt_role = "connection", rt_spec = "connection_2327", rt_order = 2327, rt_name = "inter-group-46-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2327();
  (* rt_role = "connection", rt_spec = "connection_2328", rt_order = 2328, rt_name = "inter-group-46-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2328();
  (* rt_role = "connection", rt_spec = "connection_2329", rt_order = 2329, rt_name = "inter-group-46-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2329();
  (* rt_role = "connection", rt_spec = "connection_2330", rt_order = 2330, rt_name = "inter-group-46-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2330();
  (* rt_role = "connection", rt_spec = "connection_2331", rt_order = 2331, rt_name = "inter-group-46-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2331();
  (* rt_role = "connection", rt_spec = "connection_2332", rt_order = 2332, rt_name = "inter-group-46-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2332();
  (* rt_role = "connection", rt_spec = "connection_2333", rt_order = 2333, rt_name = "inter-group-46-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2333();
  (* rt_role = "connection", rt_spec = "connection_2334", rt_order = 2334, rt_name = "inter-group-46-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2334();
  (* rt_role = "connection", rt_spec = "connection_2335", rt_order = 2335, rt_name = "inter-group-46-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2335();
  (* rt_role = "connection", rt_spec = "connection_2336", rt_order = 2336, rt_name = "inter-group-46-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2336();
  (* rt_role = "connection", rt_spec = "connection_2337", rt_order = 2337, rt_name = "inter-group-46-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2337();
  (* rt_role = "connection", rt_spec = "connection_2338", rt_order = 2338, rt_name = "inter-group-46-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2338();
  (* rt_role = "connection", rt_spec = "connection_2339", rt_order = 2339, rt_name = "inter-group-46-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2339();
  (* rt_role = "connection", rt_spec = "connection_2340", rt_order = 2340, rt_name = "inter-group-46-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2340();
  (* rt_role = "connection", rt_spec = "connection_2341", rt_order = 2341, rt_name = "inter-group-46-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2341();
  (* rt_role = "connection", rt_spec = "connection_2342", rt_order = 2342, rt_name = "inter-group-46-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2342();
  (* rt_role = "connection", rt_spec = "connection_2343", rt_order = 2343, rt_name = "inter-group-46-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2343();
  (* rt_role = "connection", rt_spec = "connection_2344", rt_order = 2344, rt_name = "inter-group-46-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2344();
  (* rt_role = "connection", rt_spec = "connection_2345", rt_order = 2345, rt_name = "inter-group-46-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2345();
  (* rt_role = "connection", rt_spec = "connection_2346", rt_order = 2346, rt_name = "inter-group-46-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2346();
  (* rt_role = "connection", rt_spec = "connection_2347", rt_order = 2347, rt_name = "inter-group-46-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2347();
  (* rt_role = "connection", rt_spec = "connection_2348", rt_order = 2348, rt_name = "inter-group-46-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2348();
  (* rt_role = "connection", rt_spec = "connection_2349", rt_order = 2349, rt_name = "inter-group-46-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2349();
  (* rt_role = "connection", rt_spec = "connection_2350", rt_order = 2350, rt_name = "inter-group-46-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_46/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2350();
  (* rt_role = "connection", rt_spec = "connection_2351", rt_order = 2351, rt_name = "inter-group-47-48", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2351();
  (* rt_role = "connection", rt_spec = "connection_2352", rt_order = 2352, rt_name = "inter-group-47-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2352();
  (* rt_role = "connection", rt_spec = "connection_2353", rt_order = 2353, rt_name = "inter-group-47-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2353();
  (* rt_role = "connection", rt_spec = "connection_2354", rt_order = 2354, rt_name = "inter-group-47-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2354();
  (* rt_role = "connection", rt_spec = "connection_2355", rt_order = 2355, rt_name = "inter-group-47-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2355();
  (* rt_role = "connection", rt_spec = "connection_2356", rt_order = 2356, rt_name = "inter-group-47-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2356();
  (* rt_role = "connection", rt_spec = "connection_2357", rt_order = 2357, rt_name = "inter-group-47-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2357();
  (* rt_role = "connection", rt_spec = "connection_2358", rt_order = 2358, rt_name = "inter-group-47-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2358();
  (* rt_role = "connection", rt_spec = "connection_2359", rt_order = 2359, rt_name = "inter-group-47-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2359();
  (* rt_role = "connection", rt_spec = "connection_2360", rt_order = 2360, rt_name = "inter-group-47-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2360();
  (* rt_role = "connection", rt_spec = "connection_2361", rt_order = 2361, rt_name = "inter-group-47-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2361();
  (* rt_role = "connection", rt_spec = "connection_2362", rt_order = 2362, rt_name = "inter-group-47-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2362();
  (* rt_role = "connection", rt_spec = "connection_2363", rt_order = 2363, rt_name = "inter-group-47-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2363();
  (* rt_role = "connection", rt_spec = "connection_2364", rt_order = 2364, rt_name = "inter-group-47-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2364();
  (* rt_role = "connection", rt_spec = "connection_2365", rt_order = 2365, rt_name = "inter-group-47-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2365();
  (* rt_role = "connection", rt_spec = "connection_2366", rt_order = 2366, rt_name = "inter-group-47-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2366();
  (* rt_role = "connection", rt_spec = "connection_2367", rt_order = 2367, rt_name = "inter-group-47-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2367();
  (* rt_role = "connection", rt_spec = "connection_2368", rt_order = 2368, rt_name = "inter-group-47-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2368();
  (* rt_role = "connection", rt_spec = "connection_2369", rt_order = 2369, rt_name = "inter-group-47-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2369();
  (* rt_role = "connection", rt_spec = "connection_2370", rt_order = 2370, rt_name = "inter-group-47-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2370();
  (* rt_role = "connection", rt_spec = "connection_2371", rt_order = 2371, rt_name = "inter-group-47-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2371();
  (* rt_role = "connection", rt_spec = "connection_2372", rt_order = 2372, rt_name = "inter-group-47-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2372();
  (* rt_role = "connection", rt_spec = "connection_2373", rt_order = 2373, rt_name = "inter-group-47-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2373();
  (* rt_role = "connection", rt_spec = "connection_2374", rt_order = 2374, rt_name = "inter-group-47-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2374();
  (* rt_role = "connection", rt_spec = "connection_2375", rt_order = 2375, rt_name = "inter-group-47-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2375();
  (* rt_role = "connection", rt_spec = "connection_2376", rt_order = 2376, rt_name = "inter-group-47-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_47/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2376();
  (* rt_role = "connection", rt_spec = "connection_2377", rt_order = 2377, rt_name = "inter-group-48-49", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2377();
  (* rt_role = "connection", rt_spec = "connection_2378", rt_order = 2378, rt_name = "inter-group-48-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2378();
  (* rt_role = "connection", rt_spec = "connection_2379", rt_order = 2379, rt_name = "inter-group-48-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2379();
  (* rt_role = "connection", rt_spec = "connection_2380", rt_order = 2380, rt_name = "inter-group-48-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2380();
  (* rt_role = "connection", rt_spec = "connection_2381", rt_order = 2381, rt_name = "inter-group-48-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2381();
  (* rt_role = "connection", rt_spec = "connection_2382", rt_order = 2382, rt_name = "inter-group-48-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2382();
  (* rt_role = "connection", rt_spec = "connection_2383", rt_order = 2383, rt_name = "inter-group-48-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2383();
  (* rt_role = "connection", rt_spec = "connection_2384", rt_order = 2384, rt_name = "inter-group-48-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2384();
  (* rt_role = "connection", rt_spec = "connection_2385", rt_order = 2385, rt_name = "inter-group-48-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2385();
  (* rt_role = "connection", rt_spec = "connection_2386", rt_order = 2386, rt_name = "inter-group-48-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2386();
  (* rt_role = "connection", rt_spec = "connection_2387", rt_order = 2387, rt_name = "inter-group-48-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2387();
  (* rt_role = "connection", rt_spec = "connection_2388", rt_order = 2388, rt_name = "inter-group-48-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2388();
  (* rt_role = "connection", rt_spec = "connection_2389", rt_order = 2389, rt_name = "inter-group-48-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2389();
  (* rt_role = "connection", rt_spec = "connection_2390", rt_order = 2390, rt_name = "inter-group-48-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2390();
  (* rt_role = "connection", rt_spec = "connection_2391", rt_order = 2391, rt_name = "inter-group-48-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2391();
  (* rt_role = "connection", rt_spec = "connection_2392", rt_order = 2392, rt_name = "inter-group-48-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2392();
  (* rt_role = "connection", rt_spec = "connection_2393", rt_order = 2393, rt_name = "inter-group-48-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2393();
  (* rt_role = "connection", rt_spec = "connection_2394", rt_order = 2394, rt_name = "inter-group-48-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2394();
  (* rt_role = "connection", rt_spec = "connection_2395", rt_order = 2395, rt_name = "inter-group-48-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2395();
  (* rt_role = "connection", rt_spec = "connection_2396", rt_order = 2396, rt_name = "inter-group-48-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2396();
  (* rt_role = "connection", rt_spec = "connection_2397", rt_order = 2397, rt_name = "inter-group-48-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2397();
  (* rt_role = "connection", rt_spec = "connection_2398", rt_order = 2398, rt_name = "inter-group-48-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2398();
  (* rt_role = "connection", rt_spec = "connection_2399", rt_order = 2399, rt_name = "inter-group-48-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2399();
  (* rt_role = "connection", rt_spec = "connection_2400", rt_order = 2400, rt_name = "inter-group-48-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2400();
  (* rt_role = "connection", rt_spec = "connection_2401", rt_order = 2401, rt_name = "inter-group-48-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_48/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2401();
  (* rt_role = "connection", rt_spec = "connection_2402", rt_order = 2402, rt_name = "inter-group-49-50", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2402();
  (* rt_role = "connection", rt_spec = "connection_2403", rt_order = 2403, rt_name = "inter-group-49-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2403();
  (* rt_role = "connection", rt_spec = "connection_2404", rt_order = 2404, rt_name = "inter-group-49-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2404();
  (* rt_role = "connection", rt_spec = "connection_2405", rt_order = 2405, rt_name = "inter-group-49-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2405();
  (* rt_role = "connection", rt_spec = "connection_2406", rt_order = 2406, rt_name = "inter-group-49-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2406();
  (* rt_role = "connection", rt_spec = "connection_2407", rt_order = 2407, rt_name = "inter-group-49-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2407();
  (* rt_role = "connection", rt_spec = "connection_2408", rt_order = 2408, rt_name = "inter-group-49-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2408();
  (* rt_role = "connection", rt_spec = "connection_2409", rt_order = 2409, rt_name = "inter-group-49-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2409();
  (* rt_role = "connection", rt_spec = "connection_2410", rt_order = 2410, rt_name = "inter-group-49-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2410();
  (* rt_role = "connection", rt_spec = "connection_2411", rt_order = 2411, rt_name = "inter-group-49-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2411();
  (* rt_role = "connection", rt_spec = "connection_2412", rt_order = 2412, rt_name = "inter-group-49-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2412();
  (* rt_role = "connection", rt_spec = "connection_2413", rt_order = 2413, rt_name = "inter-group-49-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2413();
  (* rt_role = "connection", rt_spec = "connection_2414", rt_order = 2414, rt_name = "inter-group-49-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2414();
  (* rt_role = "connection", rt_spec = "connection_2415", rt_order = 2415, rt_name = "inter-group-49-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2415();
  (* rt_role = "connection", rt_spec = "connection_2416", rt_order = 2416, rt_name = "inter-group-49-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2416();
  (* rt_role = "connection", rt_spec = "connection_2417", rt_order = 2417, rt_name = "inter-group-49-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2417();
  (* rt_role = "connection", rt_spec = "connection_2418", rt_order = 2418, rt_name = "inter-group-49-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2418();
  (* rt_role = "connection", rt_spec = "connection_2419", rt_order = 2419, rt_name = "inter-group-49-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2419();
  (* rt_role = "connection", rt_spec = "connection_2420", rt_order = 2420, rt_name = "inter-group-49-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2420();
  (* rt_role = "connection", rt_spec = "connection_2421", rt_order = 2421, rt_name = "inter-group-49-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2421();
  (* rt_role = "connection", rt_spec = "connection_2422", rt_order = 2422, rt_name = "inter-group-49-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2422();
  (* rt_role = "connection", rt_spec = "connection_2423", rt_order = 2423, rt_name = "inter-group-49-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2423();
  (* rt_role = "connection", rt_spec = "connection_2424", rt_order = 2424, rt_name = "inter-group-49-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2424();
  (* rt_role = "connection", rt_spec = "connection_2425", rt_order = 2425, rt_name = "inter-group-49-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_49/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2425();
  (* rt_role = "connection", rt_spec = "connection_2426", rt_order = 2426, rt_name = "inter-group-50-51", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2426();
  (* rt_role = "connection", rt_spec = "connection_2427", rt_order = 2427, rt_name = "inter-group-50-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2427();
  (* rt_role = "connection", rt_spec = "connection_2428", rt_order = 2428, rt_name = "inter-group-50-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2428();
  (* rt_role = "connection", rt_spec = "connection_2429", rt_order = 2429, rt_name = "inter-group-50-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2429();
  (* rt_role = "connection", rt_spec = "connection_2430", rt_order = 2430, rt_name = "inter-group-50-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2430();
  (* rt_role = "connection", rt_spec = "connection_2431", rt_order = 2431, rt_name = "inter-group-50-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2431();
  (* rt_role = "connection", rt_spec = "connection_2432", rt_order = 2432, rt_name = "inter-group-50-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2432();
  (* rt_role = "connection", rt_spec = "connection_2433", rt_order = 2433, rt_name = "inter-group-50-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2433();
  (* rt_role = "connection", rt_spec = "connection_2434", rt_order = 2434, rt_name = "inter-group-50-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2434();
  (* rt_role = "connection", rt_spec = "connection_2435", rt_order = 2435, rt_name = "inter-group-50-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2435();
  (* rt_role = "connection", rt_spec = "connection_2436", rt_order = 2436, rt_name = "inter-group-50-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2436();
  (* rt_role = "connection", rt_spec = "connection_2437", rt_order = 2437, rt_name = "inter-group-50-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2437();
  (* rt_role = "connection", rt_spec = "connection_2438", rt_order = 2438, rt_name = "inter-group-50-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2438();
  (* rt_role = "connection", rt_spec = "connection_2439", rt_order = 2439, rt_name = "inter-group-50-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2439();
  (* rt_role = "connection", rt_spec = "connection_2440", rt_order = 2440, rt_name = "inter-group-50-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2440();
  (* rt_role = "connection", rt_spec = "connection_2441", rt_order = 2441, rt_name = "inter-group-50-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2441();
  (* rt_role = "connection", rt_spec = "connection_2442", rt_order = 2442, rt_name = "inter-group-50-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2442();
  (* rt_role = "connection", rt_spec = "connection_2443", rt_order = 2443, rt_name = "inter-group-50-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2443();
  (* rt_role = "connection", rt_spec = "connection_2444", rt_order = 2444, rt_name = "inter-group-50-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2444();
  (* rt_role = "connection", rt_spec = "connection_2445", rt_order = 2445, rt_name = "inter-group-50-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2445();
  (* rt_role = "connection", rt_spec = "connection_2446", rt_order = 2446, rt_name = "inter-group-50-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2446();
  (* rt_role = "connection", rt_spec = "connection_2447", rt_order = 2447, rt_name = "inter-group-50-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2447();
  (* rt_role = "connection", rt_spec = "connection_2448", rt_order = 2448, rt_name = "inter-group-50-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_50/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2448();
  (* rt_role = "connection", rt_spec = "connection_2449", rt_order = 2449, rt_name = "inter-group-51-52", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2449();
  (* rt_role = "connection", rt_spec = "connection_2450", rt_order = 2450, rt_name = "inter-group-51-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2450();
  (* rt_role = "connection", rt_spec = "connection_2451", rt_order = 2451, rt_name = "inter-group-51-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2451();
  (* rt_role = "connection", rt_spec = "connection_2452", rt_order = 2452, rt_name = "inter-group-51-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2452();
  (* rt_role = "connection", rt_spec = "connection_2453", rt_order = 2453, rt_name = "inter-group-51-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2453();
  (* rt_role = "connection", rt_spec = "connection_2454", rt_order = 2454, rt_name = "inter-group-51-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2454();
  (* rt_role = "connection", rt_spec = "connection_2455", rt_order = 2455, rt_name = "inter-group-51-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2455();
  (* rt_role = "connection", rt_spec = "connection_2456", rt_order = 2456, rt_name = "inter-group-51-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2456();
  (* rt_role = "connection", rt_spec = "connection_2457", rt_order = 2457, rt_name = "inter-group-51-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2457();
  (* rt_role = "connection", rt_spec = "connection_2458", rt_order = 2458, rt_name = "inter-group-51-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2458();
  (* rt_role = "connection", rt_spec = "connection_2459", rt_order = 2459, rt_name = "inter-group-51-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2459();
  (* rt_role = "connection", rt_spec = "connection_2460", rt_order = 2460, rt_name = "inter-group-51-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2460();
  (* rt_role = "connection", rt_spec = "connection_2461", rt_order = 2461, rt_name = "inter-group-51-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2461();
  (* rt_role = "connection", rt_spec = "connection_2462", rt_order = 2462, rt_name = "inter-group-51-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2462();
  (* rt_role = "connection", rt_spec = "connection_2463", rt_order = 2463, rt_name = "inter-group-51-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2463();
  (* rt_role = "connection", rt_spec = "connection_2464", rt_order = 2464, rt_name = "inter-group-51-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2464();
  (* rt_role = "connection", rt_spec = "connection_2465", rt_order = 2465, rt_name = "inter-group-51-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2465();
  (* rt_role = "connection", rt_spec = "connection_2466", rt_order = 2466, rt_name = "inter-group-51-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2466();
  (* rt_role = "connection", rt_spec = "connection_2467", rt_order = 2467, rt_name = "inter-group-51-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2467();
  (* rt_role = "connection", rt_spec = "connection_2468", rt_order = 2468, rt_name = "inter-group-51-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2468();
  (* rt_role = "connection", rt_spec = "connection_2469", rt_order = 2469, rt_name = "inter-group-51-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2469();
  (* rt_role = "connection", rt_spec = "connection_2470", rt_order = 2470, rt_name = "inter-group-51-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_51/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2470();
  (* rt_role = "connection", rt_spec = "connection_2471", rt_order = 2471, rt_name = "inter-group-52-53", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2471();
  (* rt_role = "connection", rt_spec = "connection_2472", rt_order = 2472, rt_name = "inter-group-52-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2472();
  (* rt_role = "connection", rt_spec = "connection_2473", rt_order = 2473, rt_name = "inter-group-52-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2473();
  (* rt_role = "connection", rt_spec = "connection_2474", rt_order = 2474, rt_name = "inter-group-52-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2474();
  (* rt_role = "connection", rt_spec = "connection_2475", rt_order = 2475, rt_name = "inter-group-52-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2475();
  (* rt_role = "connection", rt_spec = "connection_2476", rt_order = 2476, rt_name = "inter-group-52-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2476();
  (* rt_role = "connection", rt_spec = "connection_2477", rt_order = 2477, rt_name = "inter-group-52-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2477();
  (* rt_role = "connection", rt_spec = "connection_2478", rt_order = 2478, rt_name = "inter-group-52-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2478();
  (* rt_role = "connection", rt_spec = "connection_2479", rt_order = 2479, rt_name = "inter-group-52-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2479();
  (* rt_role = "connection", rt_spec = "connection_2480", rt_order = 2480, rt_name = "inter-group-52-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2480();
  (* rt_role = "connection", rt_spec = "connection_2481", rt_order = 2481, rt_name = "inter-group-52-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2481();
  (* rt_role = "connection", rt_spec = "connection_2482", rt_order = 2482, rt_name = "inter-group-52-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2482();
  (* rt_role = "connection", rt_spec = "connection_2483", rt_order = 2483, rt_name = "inter-group-52-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2483();
  (* rt_role = "connection", rt_spec = "connection_2484", rt_order = 2484, rt_name = "inter-group-52-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2484();
  (* rt_role = "connection", rt_spec = "connection_2485", rt_order = 2485, rt_name = "inter-group-52-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2485();
  (* rt_role = "connection", rt_spec = "connection_2486", rt_order = 2486, rt_name = "inter-group-52-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2486();
  (* rt_role = "connection", rt_spec = "connection_2487", rt_order = 2487, rt_name = "inter-group-52-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2487();
  (* rt_role = "connection", rt_spec = "connection_2488", rt_order = 2488, rt_name = "inter-group-52-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2488();
  (* rt_role = "connection", rt_spec = "connection_2489", rt_order = 2489, rt_name = "inter-group-52-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2489();
  (* rt_role = "connection", rt_spec = "connection_2490", rt_order = 2490, rt_name = "inter-group-52-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2490();
  (* rt_role = "connection", rt_spec = "connection_2491", rt_order = 2491, rt_name = "inter-group-52-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_52/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2491();
  (* rt_role = "connection", rt_spec = "connection_2492", rt_order = 2492, rt_name = "inter-group-53-54", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2492();
  (* rt_role = "connection", rt_spec = "connection_2493", rt_order = 2493, rt_name = "inter-group-53-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2493();
  (* rt_role = "connection", rt_spec = "connection_2494", rt_order = 2494, rt_name = "inter-group-53-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2494();
  (* rt_role = "connection", rt_spec = "connection_2495", rt_order = 2495, rt_name = "inter-group-53-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2495();
  (* rt_role = "connection", rt_spec = "connection_2496", rt_order = 2496, rt_name = "inter-group-53-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2496();
  (* rt_role = "connection", rt_spec = "connection_2497", rt_order = 2497, rt_name = "inter-group-53-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2497();
  (* rt_role = "connection", rt_spec = "connection_2498", rt_order = 2498, rt_name = "inter-group-53-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2498();
  (* rt_role = "connection", rt_spec = "connection_2499", rt_order = 2499, rt_name = "inter-group-53-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2499();
  (* rt_role = "connection", rt_spec = "connection_2500", rt_order = 2500, rt_name = "inter-group-53-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2500();
  (* rt_role = "connection", rt_spec = "connection_2501", rt_order = 2501, rt_name = "inter-group-53-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2501();
  (* rt_role = "connection", rt_spec = "connection_2502", rt_order = 2502, rt_name = "inter-group-53-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2502();
  (* rt_role = "connection", rt_spec = "connection_2503", rt_order = 2503, rt_name = "inter-group-53-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2503();
  (* rt_role = "connection", rt_spec = "connection_2504", rt_order = 2504, rt_name = "inter-group-53-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2504();
  (* rt_role = "connection", rt_spec = "connection_2505", rt_order = 2505, rt_name = "inter-group-53-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2505();
  (* rt_role = "connection", rt_spec = "connection_2506", rt_order = 2506, rt_name = "inter-group-53-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2506();
  (* rt_role = "connection", rt_spec = "connection_2507", rt_order = 2507, rt_name = "inter-group-53-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2507();
  (* rt_role = "connection", rt_spec = "connection_2508", rt_order = 2508, rt_name = "inter-group-53-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2508();
  (* rt_role = "connection", rt_spec = "connection_2509", rt_order = 2509, rt_name = "inter-group-53-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2509();
  (* rt_role = "connection", rt_spec = "connection_2510", rt_order = 2510, rt_name = "inter-group-53-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2510();
  (* rt_role = "connection", rt_spec = "connection_2511", rt_order = 2511, rt_name = "inter-group-53-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_53/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2511();
  (* rt_role = "connection", rt_spec = "connection_2512", rt_order = 2512, rt_name = "inter-group-54-55", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2512();
  (* rt_role = "connection", rt_spec = "connection_2513", rt_order = 2513, rt_name = "inter-group-54-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2513();
  (* rt_role = "connection", rt_spec = "connection_2514", rt_order = 2514, rt_name = "inter-group-54-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2514();
  (* rt_role = "connection", rt_spec = "connection_2515", rt_order = 2515, rt_name = "inter-group-54-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2515();
  (* rt_role = "connection", rt_spec = "connection_2516", rt_order = 2516, rt_name = "inter-group-54-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2516();
  (* rt_role = "connection", rt_spec = "connection_2517", rt_order = 2517, rt_name = "inter-group-54-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2517();
  (* rt_role = "connection", rt_spec = "connection_2518", rt_order = 2518, rt_name = "inter-group-54-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2518();
  (* rt_role = "connection", rt_spec = "connection_2519", rt_order = 2519, rt_name = "inter-group-54-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2519();
  (* rt_role = "connection", rt_spec = "connection_2520", rt_order = 2520, rt_name = "inter-group-54-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2520();
  (* rt_role = "connection", rt_spec = "connection_2521", rt_order = 2521, rt_name = "inter-group-54-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2521();
  (* rt_role = "connection", rt_spec = "connection_2522", rt_order = 2522, rt_name = "inter-group-54-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2522();
  (* rt_role = "connection", rt_spec = "connection_2523", rt_order = 2523, rt_name = "inter-group-54-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2523();
  (* rt_role = "connection", rt_spec = "connection_2524", rt_order = 2524, rt_name = "inter-group-54-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2524();
  (* rt_role = "connection", rt_spec = "connection_2525", rt_order = 2525, rt_name = "inter-group-54-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2525();
  (* rt_role = "connection", rt_spec = "connection_2526", rt_order = 2526, rt_name = "inter-group-54-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2526();
  (* rt_role = "connection", rt_spec = "connection_2527", rt_order = 2527, rt_name = "inter-group-54-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2527();
  (* rt_role = "connection", rt_spec = "connection_2528", rt_order = 2528, rt_name = "inter-group-54-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2528();
  (* rt_role = "connection", rt_spec = "connection_2529", rt_order = 2529, rt_name = "inter-group-54-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2529();
  (* rt_role = "connection", rt_spec = "connection_2530", rt_order = 2530, rt_name = "inter-group-54-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_54/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2530();
  (* rt_role = "connection", rt_spec = "connection_2531", rt_order = 2531, rt_name = "inter-group-55-56", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2531();
  (* rt_role = "connection", rt_spec = "connection_2532", rt_order = 2532, rt_name = "inter-group-55-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2532();
  (* rt_role = "connection", rt_spec = "connection_2533", rt_order = 2533, rt_name = "inter-group-55-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2533();
  (* rt_role = "connection", rt_spec = "connection_2534", rt_order = 2534, rt_name = "inter-group-55-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2534();
  (* rt_role = "connection", rt_spec = "connection_2535", rt_order = 2535, rt_name = "inter-group-55-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2535();
  (* rt_role = "connection", rt_spec = "connection_2536", rt_order = 2536, rt_name = "inter-group-55-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2536();
  (* rt_role = "connection", rt_spec = "connection_2537", rt_order = 2537, rt_name = "inter-group-55-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2537();
  (* rt_role = "connection", rt_spec = "connection_2538", rt_order = 2538, rt_name = "inter-group-55-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2538();
  (* rt_role = "connection", rt_spec = "connection_2539", rt_order = 2539, rt_name = "inter-group-55-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2539();
  (* rt_role = "connection", rt_spec = "connection_2540", rt_order = 2540, rt_name = "inter-group-55-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2540();
  (* rt_role = "connection", rt_spec = "connection_2541", rt_order = 2541, rt_name = "inter-group-55-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2541();
  (* rt_role = "connection", rt_spec = "connection_2542", rt_order = 2542, rt_name = "inter-group-55-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2542();
  (* rt_role = "connection", rt_spec = "connection_2543", rt_order = 2543, rt_name = "inter-group-55-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2543();
  (* rt_role = "connection", rt_spec = "connection_2544", rt_order = 2544, rt_name = "inter-group-55-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2544();
  (* rt_role = "connection", rt_spec = "connection_2545", rt_order = 2545, rt_name = "inter-group-55-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2545();
  (* rt_role = "connection", rt_spec = "connection_2546", rt_order = 2546, rt_name = "inter-group-55-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2546();
  (* rt_role = "connection", rt_spec = "connection_2547", rt_order = 2547, rt_name = "inter-group-55-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2547();
  (* rt_role = "connection", rt_spec = "connection_2548", rt_order = 2548, rt_name = "inter-group-55-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_55/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2548();
  (* rt_role = "connection", rt_spec = "connection_2549", rt_order = 2549, rt_name = "inter-group-56-57", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2549();
  (* rt_role = "connection", rt_spec = "connection_2550", rt_order = 2550, rt_name = "inter-group-56-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2550();
  (* rt_role = "connection", rt_spec = "connection_2551", rt_order = 2551, rt_name = "inter-group-56-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2551();
  (* rt_role = "connection", rt_spec = "connection_2552", rt_order = 2552, rt_name = "inter-group-56-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2552();
  (* rt_role = "connection", rt_spec = "connection_2553", rt_order = 2553, rt_name = "inter-group-56-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2553();
  (* rt_role = "connection", rt_spec = "connection_2554", rt_order = 2554, rt_name = "inter-group-56-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2554();
  (* rt_role = "connection", rt_spec = "connection_2555", rt_order = 2555, rt_name = "inter-group-56-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2555();
  (* rt_role = "connection", rt_spec = "connection_2556", rt_order = 2556, rt_name = "inter-group-56-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2556();
  (* rt_role = "connection", rt_spec = "connection_2557", rt_order = 2557, rt_name = "inter-group-56-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2557();
  (* rt_role = "connection", rt_spec = "connection_2558", rt_order = 2558, rt_name = "inter-group-56-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2558();
  (* rt_role = "connection", rt_spec = "connection_2559", rt_order = 2559, rt_name = "inter-group-56-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2559();
  (* rt_role = "connection", rt_spec = "connection_2560", rt_order = 2560, rt_name = "inter-group-56-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2560();
  (* rt_role = "connection", rt_spec = "connection_2561", rt_order = 2561, rt_name = "inter-group-56-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2561();
  (* rt_role = "connection", rt_spec = "connection_2562", rt_order = 2562, rt_name = "inter-group-56-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2562();
  (* rt_role = "connection", rt_spec = "connection_2563", rt_order = 2563, rt_name = "inter-group-56-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2563();
  (* rt_role = "connection", rt_spec = "connection_2564", rt_order = 2564, rt_name = "inter-group-56-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2564();
  (* rt_role = "connection", rt_spec = "connection_2565", rt_order = 2565, rt_name = "inter-group-56-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_56/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2565();
  (* rt_role = "connection", rt_spec = "connection_2566", rt_order = 2566, rt_name = "inter-group-57-58", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2566();
  (* rt_role = "connection", rt_spec = "connection_2567", rt_order = 2567, rt_name = "inter-group-57-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2567();
  (* rt_role = "connection", rt_spec = "connection_2568", rt_order = 2568, rt_name = "inter-group-57-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2568();
  (* rt_role = "connection", rt_spec = "connection_2569", rt_order = 2569, rt_name = "inter-group-57-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2569();
  (* rt_role = "connection", rt_spec = "connection_2570", rt_order = 2570, rt_name = "inter-group-57-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2570();
  (* rt_role = "connection", rt_spec = "connection_2571", rt_order = 2571, rt_name = "inter-group-57-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2571();
  (* rt_role = "connection", rt_spec = "connection_2572", rt_order = 2572, rt_name = "inter-group-57-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2572();
  (* rt_role = "connection", rt_spec = "connection_2573", rt_order = 2573, rt_name = "inter-group-57-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2573();
  (* rt_role = "connection", rt_spec = "connection_2574", rt_order = 2574, rt_name = "inter-group-57-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2574();
  (* rt_role = "connection", rt_spec = "connection_2575", rt_order = 2575, rt_name = "inter-group-57-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2575();
  (* rt_role = "connection", rt_spec = "connection_2576", rt_order = 2576, rt_name = "inter-group-57-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2576();
  (* rt_role = "connection", rt_spec = "connection_2577", rt_order = 2577, rt_name = "inter-group-57-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2577();
  (* rt_role = "connection", rt_spec = "connection_2578", rt_order = 2578, rt_name = "inter-group-57-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2578();
  (* rt_role = "connection", rt_spec = "connection_2579", rt_order = 2579, rt_name = "inter-group-57-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2579();
  (* rt_role = "connection", rt_spec = "connection_2580", rt_order = 2580, rt_name = "inter-group-57-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2580();
  (* rt_role = "connection", rt_spec = "connection_2581", rt_order = 2581, rt_name = "inter-group-57-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_57/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2581();
  (* rt_role = "connection", rt_spec = "connection_2582", rt_order = 2582, rt_name = "inter-group-58-59", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2582();
  (* rt_role = "connection", rt_spec = "connection_2583", rt_order = 2583, rt_name = "inter-group-58-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2583();
  (* rt_role = "connection", rt_spec = "connection_2584", rt_order = 2584, rt_name = "inter-group-58-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2584();
  (* rt_role = "connection", rt_spec = "connection_2585", rt_order = 2585, rt_name = "inter-group-58-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2585();
  (* rt_role = "connection", rt_spec = "connection_2586", rt_order = 2586, rt_name = "inter-group-58-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2586();
  (* rt_role = "connection", rt_spec = "connection_2587", rt_order = 2587, rt_name = "inter-group-58-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2587();
  (* rt_role = "connection", rt_spec = "connection_2588", rt_order = 2588, rt_name = "inter-group-58-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2588();
  (* rt_role = "connection", rt_spec = "connection_2589", rt_order = 2589, rt_name = "inter-group-58-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2589();
  (* rt_role = "connection", rt_spec = "connection_2590", rt_order = 2590, rt_name = "inter-group-58-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2590();
  (* rt_role = "connection", rt_spec = "connection_2591", rt_order = 2591, rt_name = "inter-group-58-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2591();
  (* rt_role = "connection", rt_spec = "connection_2592", rt_order = 2592, rt_name = "inter-group-58-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2592();
  (* rt_role = "connection", rt_spec = "connection_2593", rt_order = 2593, rt_name = "inter-group-58-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2593();
  (* rt_role = "connection", rt_spec = "connection_2594", rt_order = 2594, rt_name = "inter-group-58-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2594();
  (* rt_role = "connection", rt_spec = "connection_2595", rt_order = 2595, rt_name = "inter-group-58-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2595();
  (* rt_role = "connection", rt_spec = "connection_2596", rt_order = 2596, rt_name = "inter-group-58-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_58/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2596();
  (* rt_role = "connection", rt_spec = "connection_2597", rt_order = 2597, rt_name = "inter-group-59-60", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2597();
  (* rt_role = "connection", rt_spec = "connection_2598", rt_order = 2598, rt_name = "inter-group-59-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2598();
  (* rt_role = "connection", rt_spec = "connection_2599", rt_order = 2599, rt_name = "inter-group-59-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2599();
  (* rt_role = "connection", rt_spec = "connection_2600", rt_order = 2600, rt_name = "inter-group-59-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2600();
  (* rt_role = "connection", rt_spec = "connection_2601", rt_order = 2601, rt_name = "inter-group-59-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2601();
  (* rt_role = "connection", rt_spec = "connection_2602", rt_order = 2602, rt_name = "inter-group-59-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2602();
  (* rt_role = "connection", rt_spec = "connection_2603", rt_order = 2603, rt_name = "inter-group-59-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2603();
  (* rt_role = "connection", rt_spec = "connection_2604", rt_order = 2604, rt_name = "inter-group-59-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2604();
  (* rt_role = "connection", rt_spec = "connection_2605", rt_order = 2605, rt_name = "inter-group-59-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2605();
  (* rt_role = "connection", rt_spec = "connection_2606", rt_order = 2606, rt_name = "inter-group-59-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2606();
  (* rt_role = "connection", rt_spec = "connection_2607", rt_order = 2607, rt_name = "inter-group-59-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2607();
  (* rt_role = "connection", rt_spec = "connection_2608", rt_order = 2608, rt_name = "inter-group-59-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2608();
  (* rt_role = "connection", rt_spec = "connection_2609", rt_order = 2609, rt_name = "inter-group-59-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2609();
  (* rt_role = "connection", rt_spec = "connection_2610", rt_order = 2610, rt_name = "inter-group-59-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_59/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2610();
  (* rt_role = "connection", rt_spec = "connection_2611", rt_order = 2611, rt_name = "inter-group-60-61", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2611();
  (* rt_role = "connection", rt_spec = "connection_2612", rt_order = 2612, rt_name = "inter-group-60-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2612();
  (* rt_role = "connection", rt_spec = "connection_2613", rt_order = 2613, rt_name = "inter-group-60-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2613();
  (* rt_role = "connection", rt_spec = "connection_2614", rt_order = 2614, rt_name = "inter-group-60-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2614();
  (* rt_role = "connection", rt_spec = "connection_2615", rt_order = 2615, rt_name = "inter-group-60-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2615();
  (* rt_role = "connection", rt_spec = "connection_2616", rt_order = 2616, rt_name = "inter-group-60-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2616();
  (* rt_role = "connection", rt_spec = "connection_2617", rt_order = 2617, rt_name = "inter-group-60-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2617();
  (* rt_role = "connection", rt_spec = "connection_2618", rt_order = 2618, rt_name = "inter-group-60-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2618();
  (* rt_role = "connection", rt_spec = "connection_2619", rt_order = 2619, rt_name = "inter-group-60-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2619();
  (* rt_role = "connection", rt_spec = "connection_2620", rt_order = 2620, rt_name = "inter-group-60-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2620();
  (* rt_role = "connection", rt_spec = "connection_2621", rt_order = 2621, rt_name = "inter-group-60-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2621();
  (* rt_role = "connection", rt_spec = "connection_2622", rt_order = 2622, rt_name = "inter-group-60-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2622();
  (* rt_role = "connection", rt_spec = "connection_2623", rt_order = 2623, rt_name = "inter-group-60-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_60/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2623();
  (* rt_role = "connection", rt_spec = "connection_2624", rt_order = 2624, rt_name = "inter-group-61-62", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2624();
  (* rt_role = "connection", rt_spec = "connection_2625", rt_order = 2625, rt_name = "inter-group-61-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2625();
  (* rt_role = "connection", rt_spec = "connection_2626", rt_order = 2626, rt_name = "inter-group-61-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2626();
  (* rt_role = "connection", rt_spec = "connection_2627", rt_order = 2627, rt_name = "inter-group-61-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2627();
  (* rt_role = "connection", rt_spec = "connection_2628", rt_order = 2628, rt_name = "inter-group-61-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2628();
  (* rt_role = "connection", rt_spec = "connection_2629", rt_order = 2629, rt_name = "inter-group-61-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2629();
  (* rt_role = "connection", rt_spec = "connection_2630", rt_order = 2630, rt_name = "inter-group-61-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2630();
  (* rt_role = "connection", rt_spec = "connection_2631", rt_order = 2631, rt_name = "inter-group-61-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2631();
  (* rt_role = "connection", rt_spec = "connection_2632", rt_order = 2632, rt_name = "inter-group-61-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2632();
  (* rt_role = "connection", rt_spec = "connection_2633", rt_order = 2633, rt_name = "inter-group-61-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2633();
  (* rt_role = "connection", rt_spec = "connection_2634", rt_order = 2634, rt_name = "inter-group-61-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2634();
  (* rt_role = "connection", rt_spec = "connection_2635", rt_order = 2635, rt_name = "inter-group-61-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_61/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2635();
  (* rt_role = "connection", rt_spec = "connection_2636", rt_order = 2636, rt_name = "inter-group-62-63", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2636();
  (* rt_role = "connection", rt_spec = "connection_2637", rt_order = 2637, rt_name = "inter-group-62-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2637();
  (* rt_role = "connection", rt_spec = "connection_2638", rt_order = 2638, rt_name = "inter-group-62-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2638();
  (* rt_role = "connection", rt_spec = "connection_2639", rt_order = 2639, rt_name = "inter-group-62-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2639();
  (* rt_role = "connection", rt_spec = "connection_2640", rt_order = 2640, rt_name = "inter-group-62-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2640();
  (* rt_role = "connection", rt_spec = "connection_2641", rt_order = 2641, rt_name = "inter-group-62-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2641();
  (* rt_role = "connection", rt_spec = "connection_2642", rt_order = 2642, rt_name = "inter-group-62-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2642();
  (* rt_role = "connection", rt_spec = "connection_2643", rt_order = 2643, rt_name = "inter-group-62-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2643();
  (* rt_role = "connection", rt_spec = "connection_2644", rt_order = 2644, rt_name = "inter-group-62-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2644();
  (* rt_role = "connection", rt_spec = "connection_2645", rt_order = 2645, rt_name = "inter-group-62-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2645();
  (* rt_role = "connection", rt_spec = "connection_2646", rt_order = 2646, rt_name = "inter-group-62-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_62/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2646();
  (* rt_role = "connection", rt_spec = "connection_2647", rt_order = 2647, rt_name = "inter-group-63-64", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2647();
  (* rt_role = "connection", rt_spec = "connection_2648", rt_order = 2648, rt_name = "inter-group-63-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2648();
  (* rt_role = "connection", rt_spec = "connection_2649", rt_order = 2649, rt_name = "inter-group-63-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2649();
  (* rt_role = "connection", rt_spec = "connection_2650", rt_order = 2650, rt_name = "inter-group-63-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2650();
  (* rt_role = "connection", rt_spec = "connection_2651", rt_order = 2651, rt_name = "inter-group-63-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2651();
  (* rt_role = "connection", rt_spec = "connection_2652", rt_order = 2652, rt_name = "inter-group-63-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2652();
  (* rt_role = "connection", rt_spec = "connection_2653", rt_order = 2653, rt_name = "inter-group-63-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2653();
  (* rt_role = "connection", rt_spec = "connection_2654", rt_order = 2654, rt_name = "inter-group-63-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2654();
  (* rt_role = "connection", rt_spec = "connection_2655", rt_order = 2655, rt_name = "inter-group-63-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2655();
  (* rt_role = "connection", rt_spec = "connection_2656", rt_order = 2656, rt_name = "inter-group-63-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_63/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2656();
  (* rt_role = "connection", rt_spec = "connection_2657", rt_order = 2657, rt_name = "inter-group-64-65", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2657();
  (* rt_role = "connection", rt_spec = "connection_2658", rt_order = 2658, rt_name = "inter-group-64-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2658();
  (* rt_role = "connection", rt_spec = "connection_2659", rt_order = 2659, rt_name = "inter-group-64-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2659();
  (* rt_role = "connection", rt_spec = "connection_2660", rt_order = 2660, rt_name = "inter-group-64-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2660();
  (* rt_role = "connection", rt_spec = "connection_2661", rt_order = 2661, rt_name = "inter-group-64-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2661();
  (* rt_role = "connection", rt_spec = "connection_2662", rt_order = 2662, rt_name = "inter-group-64-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2662();
  (* rt_role = "connection", rt_spec = "connection_2663", rt_order = 2663, rt_name = "inter-group-64-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2663();
  (* rt_role = "connection", rt_spec = "connection_2664", rt_order = 2664, rt_name = "inter-group-64-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2664();
  (* rt_role = "connection", rt_spec = "connection_2665", rt_order = 2665, rt_name = "inter-group-64-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_64/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2665();
  (* rt_role = "connection", rt_spec = "connection_2666", rt_order = 2666, rt_name = "inter-group-65-66", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2666();
  (* rt_role = "connection", rt_spec = "connection_2667", rt_order = 2667, rt_name = "inter-group-65-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2667();
  (* rt_role = "connection", rt_spec = "connection_2668", rt_order = 2668, rt_name = "inter-group-65-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2668();
  (* rt_role = "connection", rt_spec = "connection_2669", rt_order = 2669, rt_name = "inter-group-65-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2669();
  (* rt_role = "connection", rt_spec = "connection_2670", rt_order = 2670, rt_name = "inter-group-65-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2670();
  (* rt_role = "connection", rt_spec = "connection_2671", rt_order = 2671, rt_name = "inter-group-65-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2671();
  (* rt_role = "connection", rt_spec = "connection_2672", rt_order = 2672, rt_name = "inter-group-65-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2672();
  (* rt_role = "connection", rt_spec = "connection_2673", rt_order = 2673, rt_name = "inter-group-65-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_65/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2673();
  (* rt_role = "connection", rt_spec = "connection_2674", rt_order = 2674, rt_name = "inter-group-66-67", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2674();
  (* rt_role = "connection", rt_spec = "connection_2675", rt_order = 2675, rt_name = "inter-group-66-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2675();
  (* rt_role = "connection", rt_spec = "connection_2676", rt_order = 2676, rt_name = "inter-group-66-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2676();
  (* rt_role = "connection", rt_spec = "connection_2677", rt_order = 2677, rt_name = "inter-group-66-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2677();
  (* rt_role = "connection", rt_spec = "connection_2678", rt_order = 2678, rt_name = "inter-group-66-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2678();
  (* rt_role = "connection", rt_spec = "connection_2679", rt_order = 2679, rt_name = "inter-group-66-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2679();
  (* rt_role = "connection", rt_spec = "connection_2680", rt_order = 2680, rt_name = "inter-group-66-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_66/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2680();
  (* rt_role = "connection", rt_spec = "connection_2681", rt_order = 2681, rt_name = "inter-group-67-68", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2681();
  (* rt_role = "connection", rt_spec = "connection_2682", rt_order = 2682, rt_name = "inter-group-67-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2682();
  (* rt_role = "connection", rt_spec = "connection_2683", rt_order = 2683, rt_name = "inter-group-67-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2683();
  (* rt_role = "connection", rt_spec = "connection_2684", rt_order = 2684, rt_name = "inter-group-67-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2684();
  (* rt_role = "connection", rt_spec = "connection_2685", rt_order = 2685, rt_name = "inter-group-67-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2685();
  (* rt_role = "connection", rt_spec = "connection_2686", rt_order = 2686, rt_name = "inter-group-67-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_67/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2686();
  (* rt_role = "connection", rt_spec = "connection_2687", rt_order = 2687, rt_name = "inter-group-68-69", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2687();
  (* rt_role = "connection", rt_spec = "connection_2688", rt_order = 2688, rt_name = "inter-group-68-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2688();
  (* rt_role = "connection", rt_spec = "connection_2689", rt_order = 2689, rt_name = "inter-group-68-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2689();
  (* rt_role = "connection", rt_spec = "connection_2690", rt_order = 2690, rt_name = "inter-group-68-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2690();
  (* rt_role = "connection", rt_spec = "connection_2691", rt_order = 2691, rt_name = "inter-group-68-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_68/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2691();
  (* rt_role = "connection", rt_spec = "connection_2692", rt_order = 2692, rt_name = "inter-group-69-70", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2692();
  (* rt_role = "connection", rt_spec = "connection_2693", rt_order = 2693, rt_name = "inter-group-69-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2693();
  (* rt_role = "connection", rt_spec = "connection_2694", rt_order = 2694, rt_name = "inter-group-69-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2694();
  (* rt_role = "connection", rt_spec = "connection_2695", rt_order = 2695, rt_name = "inter-group-69-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_69/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2695();
  (* rt_role = "connection", rt_spec = "connection_2696", rt_order = 2696, rt_name = "inter-group-70-71", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2696();
  (* rt_role = "connection", rt_spec = "connection_2697", rt_order = 2697, rt_name = "inter-group-70-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2697();
  (* rt_role = "connection", rt_spec = "connection_2698", rt_order = 2698, rt_name = "inter-group-70-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_70/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2698();
  (* rt_role = "connection", rt_spec = "connection_2699", rt_order = 2699, rt_name = "inter-group-71-72", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2699();
  (* rt_role = "connection", rt_spec = "connection_2700", rt_order = 2700, rt_name = "inter-group-71-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_71/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2700();
  (* rt_role = "connection", rt_spec = "connection_2701", rt_order = 2701, rt_name = "inter-group-72-73", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_72/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_73/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2701();
  (* rt_role = "connection", rt_spec = "connection_2702", rt_order = 2702, rt_name = "endpoint-to-group", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_*/RACK_*/*.compute", rt_to = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2702();
endmodule
