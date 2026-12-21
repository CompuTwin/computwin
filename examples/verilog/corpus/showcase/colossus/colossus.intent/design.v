// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_47c6293db269" *)
module compute_node_47c6293db269();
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
    compute_node_47c6293db269 n0_node();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_836fcbcce55f n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_690e956df829" *)
module switch_node_690e956df829();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "core", rt_count = "null" *)
  switch_node_690e956df829 n0_core();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_0bc46dc35356" *)
module patch_panel_node_0bc46dc35356();
endmodule

(* rt_kind = "switch", rt_spec = "node_3dc8c5e8b32c" *)
module switch_node_3dc8c5e8b32c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_0bc46dc35356 n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_3dc8c5e8b32c n1_leaf();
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

(* rt_kind = "rack", rt_spec = "node_1f59ebf716de" *)
module rack_node_1f59ebf716de();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "plane", rt_spec = "node_557b72225622" *)
module plane_node_557b72225622 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4f8bd3ebd8b5" *)
module plane_node_4f8bd3ebd8b5 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_83d55099ce91" *)
module plane_node_83d55099ce91 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_da7614ee01df" *)
module plane_node_da7614ee01df #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_7fa03b1c7ba1" *)
module plane_node_7fa03b1c7ba1 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a6ced74e4c24" *)
module plane_node_a6ced74e4c24 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_861397551e03" *)
module plane_node_861397551e03 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_635bc41d0b43" *)
module plane_node_635bc41d0b43 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7a7557052378" *)
module row_node_7a7557052378 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_1eecccfd30b6" *)
module row_node_1eecccfd30b6 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_4f6652917593" *)
module row_node_4f6652917593 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_04a53849254c" *)
module row_node_04a53849254c #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_b168bae85fbc" *)
module row_node_b168bae85fbc #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_3de0e5e0696e" *)
module row_node_3de0e5e0696e #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_dd35778759fc" *)
module row_node_dd35778759fc #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_557b72225622 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_4f8bd3ebd8b5 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_83d55099ce91 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_da7614ee01df n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_7fa03b1c7ba1 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_a6ced74e4c24 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_861397551e03 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_635bc41d0b43 n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "plane", rt_spec = "node_b7af66e603b9" *)
module plane_node_b7af66e603b9 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_1b5598cb6850" *)
module plane_node_1b5598cb6850 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_19135653ea64" *)
module plane_node_19135653ea64 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_d3d76a15be67" *)
module plane_node_d3d76a15be67 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_0238aab63659" *)
module plane_node_0238aab63659 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_230aac9e7380" *)
module plane_node_230aac9e7380 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_7d2a6edb3f67" *)
module plane_node_7d2a6edb3f67 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_004eb461d9bd" *)
module plane_node_004eb461d9bd #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_fa131eba562e" *)
module row_node_fa131eba562e #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_b7af66e603b9 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_1b5598cb6850 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_19135653ea64 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_d3d76a15be67 n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_0238aab63659 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_230aac9e7380 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_7d2a6edb3f67 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_004eb461d9bd n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_14a816d7d0f5" *)
module row_node_14a816d7d0f5 #(
    parameter COUNT_0 = 46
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

(* rt_kind = "row", rt_spec = "node_ecf12056d956" *)
module row_node_ecf12056d956 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_757e1417a58d" *)
module plane_node_757e1417a58d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_14a816d7d0f5 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_ecf12056d956 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_13007f8be039" *)
module row_node_13007f8be039 #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_6c42c03765a9" *)
module row_node_6c42c03765a9 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_71d0f420dbed" *)
module plane_node_71d0f420dbed();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_13007f8be039 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_6c42c03765a9 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_de48ce29113b" *)
module row_node_de48ce29113b #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_d7944983cf1c" *)
module row_node_d7944983cf1c #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_bc223575da80" *)
module plane_node_bc223575da80();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_de48ce29113b n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_d7944983cf1c n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_5067e36773e2" *)
module row_node_5067e36773e2 #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_dcda69440999" *)
module row_node_dcda69440999 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_45ce8f93880d" *)
module plane_node_45ce8f93880d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_5067e36773e2 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_dcda69440999 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_d72bac40e6cf" *)
module row_node_d72bac40e6cf #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_c64ac0d61687" *)
module row_node_c64ac0d61687 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_37c7430072aa" *)
module plane_node_37c7430072aa();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_d72bac40e6cf n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_c64ac0d61687 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_13447071ad1f" *)
module row_node_13447071ad1f #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_db820b8e3952" *)
module row_node_db820b8e3952 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a015fb664a9a" *)
module plane_node_a015fb664a9a();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_13447071ad1f n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_db820b8e3952 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_7a86370195bb" *)
module row_node_7a86370195bb #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a034b3bd75d1" *)
module row_node_a034b3bd75d1 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a4f3ac2f658b" *)
module plane_node_a4f3ac2f658b();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_7a86370195bb n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_a034b3bd75d1 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_056f1a477572" *)
module row_node_056f1a477572 #(
    parameter COUNT_0 = 46
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_2972daf9f2bb" *)
module row_node_2972daf9f2bb #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_2a89247d21ed" *)
module plane_node_2a89247d21ed();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_056f1a477572 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_2972daf9f2bb n1_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_21e8d37b3c2e" *)
module hall_node_21e8d37b3c2e();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_5e0d6c3ead36" *)
module hall_node_5e0d6c3ead36();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_a6657b8dd2f3" *)
module hall_node_a6657b8dd2f3();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_a81872cff762" *)
module hall_node_a81872cff762();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_feaaac121ae9" *)
module hall_node_feaaac121ae9();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_ade881194fd2" *)
module hall_node_ade881194fd2();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_80eade129d93" *)
module hall_node_80eade129d93();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_6958897a71cd" *)
module hall_node_6958897a71cd();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_271a63357e31" *)
module hall_node_271a63357e31();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_ed13ccea2a3a" *)
module hall_node_ed13ccea2a3a();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_4122d0803906" *)
module hall_node_4122d0803906();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_d153d78c7fb8" *)
module hall_node_d153d78c7fb8();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_f152e90708ef" *)
module hall_node_f152e90708ef();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_f880de59f40f" *)
module hall_node_f880de59f40f();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_fa131eba562e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "row", rt_spec = "node_0899b36205d7" *)
module row_node_0899b36205d7 #(
    parameter COUNT_0 = 15
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_b7af66e603b9 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_1b5598cb6850 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_19135653ea64 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_d3d76a15be67 n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_0238aab63659 n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_230aac9e7380 n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_7d2a6edb3f67 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_004eb461d9bd n8_LEAF_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_adf7a0aaac75" *)
module hall_node_adf7a0aaac75();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_0899b36205d7 n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_aad4d5ee0f6a" *)
module hall_node_aad4d5ee0f6a();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_0899b36205d7 n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "hall", rt_spec = "node_7713c0302659" *)
module hall_node_7713c0302659();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_7a7557052378 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_1eecccfd30b6 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_4f6652917593 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_04a53849254c n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b168bae85fbc n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_3de0e5e0696e n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_dd35778759fc n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_0899b36205d7 n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_757e1417a58d n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_71d0f420dbed n9_PLANE_1();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_bc223575da80 n10_PLANE_2();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_45ce8f93880d n11_PLANE_3();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_37c7430072aa n12_PLANE_4();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_a015fb664a9a n13_PLANE_5();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_a4f3ac2f658b n14_PLANE_6();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_2a89247d21ed n15_PLANE_7();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_70268f3a05bb" *)
module datacenter_node_70268f3a05bb();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL_0", rt_count = "null" *)
  hall_node_21e8d37b3c2e n0_HALL_0();
  (* rt_role = "node", rt_order = 1, rt_name = "HALL_1", rt_count = "null" *)
  hall_node_5e0d6c3ead36 n1_HALL_1();
  (* rt_role = "node", rt_order = 2, rt_name = "HALL_2", rt_count = "null" *)
  hall_node_a6657b8dd2f3 n2_HALL_2();
  (* rt_role = "node", rt_order = 3, rt_name = "HALL_3", rt_count = "null" *)
  hall_node_a81872cff762 n3_HALL_3();
  (* rt_role = "node", rt_order = 4, rt_name = "HALL_4", rt_count = "null" *)
  hall_node_feaaac121ae9 n4_HALL_4();
  (* rt_role = "node", rt_order = 5, rt_name = "HALL_5", rt_count = "null" *)
  hall_node_ade881194fd2 n5_HALL_5();
  (* rt_role = "node", rt_order = 6, rt_name = "HALL_6", rt_count = "null" *)
  hall_node_80eade129d93 n6_HALL_6();
  (* rt_role = "node", rt_order = 7, rt_name = "HALL_7", rt_count = "null" *)
  hall_node_6958897a71cd n7_HALL_7();
  (* rt_role = "node", rt_order = 8, rt_name = "HALL_8", rt_count = "null" *)
  hall_node_271a63357e31 n8_HALL_8();
  (* rt_role = "node", rt_order = 9, rt_name = "HALL_9", rt_count = "null" *)
  hall_node_ed13ccea2a3a n9_HALL_9();
  (* rt_role = "node", rt_order = 10, rt_name = "HALL_10", rt_count = "null" *)
  hall_node_4122d0803906 n10_HALL_10();
  (* rt_role = "node", rt_order = 11, rt_name = "HALL_11", rt_count = "null" *)
  hall_node_d153d78c7fb8 n11_HALL_11();
  (* rt_role = "node", rt_order = 12, rt_name = "HALL_12", rt_count = "null" *)
  hall_node_f152e90708ef n12_HALL_12();
  (* rt_role = "node", rt_order = 13, rt_name = "HALL_13", rt_count = "null" *)
  hall_node_f880de59f40f n13_HALL_13();
  (* rt_role = "node", rt_order = 14, rt_name = "HALL_14", rt_count = "null" *)
  hall_node_adf7a0aaac75 n14_HALL_14();
  (* rt_role = "node", rt_order = 15, rt_name = "HALL_15", rt_count = "null" *)
  hall_node_aad4d5ee0f6a n15_HALL_15();
  (* rt_role = "node", rt_order = 16, rt_name = "HALL_16", rt_count = "null" *)
  hall_node_7713c0302659 n16_HALL_16();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_70268f3a05bb n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
  (* rt_role = "definition" *)
  template_spine_rack definition_3();
endmodule
