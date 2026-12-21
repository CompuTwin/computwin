// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_377fba1ce37a" *)
module compute_node_377fba1ce37a();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_ada7f9acfda0" *)
module patch_panel_node_ada7f9acfda0();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "fanout_compute_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_377fba1ce37a n0_fanout_compute_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_ada7f9acfda0 n1_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_789c54243236" *)
module switch_node_789c54243236();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_789c54243236 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_ada73dda5a77" *)
module switch_node_ada73dda5a77();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_ada73dda5a77 n0_spine();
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

(* rt_kind = "plane", rt_spec = "node_1380bcdc7d0d" *)
module plane_node_1380bcdc7d0d #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9570627f8887" *)
module plane_node_9570627f8887 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_73446e8dcef7" *)
module plane_node_73446e8dcef7 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_32d04fff8e82" *)
module plane_node_32d04fff8e82 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_0b8a4e22636b" *)
module plane_node_0b8a4e22636b #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_b6411a7017af" *)
module plane_node_b6411a7017af #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_ca02a859b229" *)
module plane_node_ca02a859b229 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4f3bbf51d297" *)
module plane_node_4f3bbf51d297 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f39255497918" *)
module plane_node_f39255497918 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_baec9bbc5b4c" *)
module plane_node_baec9bbc5b4c #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_d7aa04e4d6f9" *)
module plane_node_d7aa04e4d6f9 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_2df43ef95264" *)
module plane_node_2df43ef95264 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_22a27da6f972" *)
module plane_node_22a27da6f972 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_69fa6c40ef0f" *)
module plane_node_69fa6c40ef0f #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_609fe1f3326c" *)
module plane_node_609fe1f3326c #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4ed6fe6bb01f" *)
module plane_node_4ed6fe6bb01f #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_60b4ba53450f" *)
module row_node_60b4ba53450f #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_1380bcdc7d0d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_9570627f8887 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_73446e8dcef7 n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_32d04fff8e82 n4_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_0b8a4e22636b n5_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_b6411a7017af n6_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_ca02a859b229 n7_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_4f3bbf51d297 n8_LEAF_PLANE_7();
  (* rt_role = "node", rt_order = 9, rt_name = "LEAF_PLANE_8", rt_count = "null" *)
  plane_node_f39255497918 n9_LEAF_PLANE_8();
  (* rt_role = "node", rt_order = 10, rt_name = "LEAF_PLANE_9", rt_count = "null" *)
  plane_node_baec9bbc5b4c n10_LEAF_PLANE_9();
  (* rt_role = "node", rt_order = 11, rt_name = "LEAF_PLANE_10", rt_count = "null" *)
  plane_node_d7aa04e4d6f9 n11_LEAF_PLANE_10();
  (* rt_role = "node", rt_order = 12, rt_name = "LEAF_PLANE_11", rt_count = "null" *)
  plane_node_2df43ef95264 n12_LEAF_PLANE_11();
  (* rt_role = "node", rt_order = 13, rt_name = "LEAF_PLANE_12", rt_count = "null" *)
  plane_node_22a27da6f972 n13_LEAF_PLANE_12();
  (* rt_role = "node", rt_order = 14, rt_name = "LEAF_PLANE_13", rt_count = "null" *)
  plane_node_69fa6c40ef0f n14_LEAF_PLANE_13();
  (* rt_role = "node", rt_order = 15, rt_name = "LEAF_PLANE_14", rt_count = "null" *)
  plane_node_609fe1f3326c n15_LEAF_PLANE_14();
  (* rt_role = "node", rt_order = 16, rt_name = "LEAF_PLANE_15", rt_count = "null" *)
  plane_node_4ed6fe6bb01f n16_LEAF_PLANE_15();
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

(* rt_kind = "plane", rt_spec = "node_ef2a390285c0" *)
module plane_node_ef2a390285c0();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2fa76b7f2042 n0_SPINE_ROW();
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

(* rt_kind = "plane", rt_spec = "node_bde6fff5936e" *)
module plane_node_bde6fff5936e();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c550127f8d9c n0_SPINE_ROW();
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

(* rt_kind = "plane", rt_spec = "node_8b2ef674f51c" *)
module plane_node_8b2ef674f51c();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_41386c7cccdd n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_691cb98280c4" *)
module row_node_691cb98280c4 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f51884a4bb0f" *)
module plane_node_f51884a4bb0f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_691cb98280c4 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c8e8b2947b7a" *)
module row_node_c8e8b2947b7a #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_fe2f5eb54df1" *)
module plane_node_fe2f5eb54df1();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c8e8b2947b7a n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_b46b40ce9ccb" *)
module row_node_b46b40ce9ccb #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e920747ffee6" *)
module plane_node_e920747ffee6();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_b46b40ce9ccb n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_f8269a201d6e" *)
module row_node_f8269a201d6e #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4e70b2df9d20" *)
module plane_node_4e70b2df9d20();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_f8269a201d6e n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_e1be83a314a9" *)
module row_node_e1be83a314a9 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_14e445dc6ba3" *)
module plane_node_14e445dc6ba3();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_e1be83a314a9 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_9b8efec90de2" *)
module row_node_9b8efec90de2 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4b367925ef8e" *)
module plane_node_4b367925ef8e();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_9b8efec90de2 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_ba6dc9330e8a" *)
module row_node_ba6dc9330e8a #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a6efa5201b59" *)
module plane_node_a6efa5201b59();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_ba6dc9330e8a n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_41ca26a6584c" *)
module row_node_41ca26a6584c #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_7ddd1ac628ba" *)
module plane_node_7ddd1ac628ba();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_41ca26a6584c n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_b314cb5733fb" *)
module row_node_b314cb5733fb #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_14a1cf8fa1fd" *)
module plane_node_14a1cf8fa1fd();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_b314cb5733fb n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_813d387ac678" *)
module row_node_813d387ac678 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_3f071991b4d9" *)
module plane_node_3f071991b4d9();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_813d387ac678 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_59739d3d73f4" *)
module row_node_59739d3d73f4 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f169d25e697d" *)
module plane_node_f169d25e697d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_59739d3d73f4 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_8b0b64457bac" *)
module row_node_8b0b64457bac #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9c6856ff6c84" *)
module plane_node_9c6856ff6c84();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_8b0b64457bac n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_6c6167fc4551" *)
module row_node_6c6167fc4551 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_1863566289ad" *)
module plane_node_1863566289ad();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_6c6167fc4551 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_94e34ef2498e" *)
module hall_node_94e34ef2498e #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_60b4ba53450f n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_ef2a390285c0 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_bde6fff5936e n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_8b2ef674f51c n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_f51884a4bb0f n4_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_fe2f5eb54df1 n5_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_e920747ffee6 n6_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_4e70b2df9d20 n7_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_14e445dc6ba3 n8_PLANE_7();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_8", rt_count = "null" *)
  plane_node_4b367925ef8e n9_PLANE_8();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_9", rt_count = "null" *)
  plane_node_a6efa5201b59 n10_PLANE_9();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_10", rt_count = "null" *)
  plane_node_7ddd1ac628ba n11_PLANE_10();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_11", rt_count = "null" *)
  plane_node_14a1cf8fa1fd n12_PLANE_11();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_12", rt_count = "null" *)
  plane_node_3f071991b4d9 n13_PLANE_12();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_13", rt_count = "null" *)
  plane_node_f169d25e697d n14_PLANE_13();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_14", rt_count = "null" *)
  plane_node_9c6856ff6c84 n15_PLANE_14();
  (* rt_role = "node", rt_order = 16, rt_name = "PLANE_15", rt_count = "null" *)
  plane_node_1863566289ad n16_PLANE_15();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_e169469645c6" *)
module datacenter_node_e169469645c6();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_94e34ef2498e n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_e169469645c6 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
