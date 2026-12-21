// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_c203d54fa674" *)
module compute_node_c203d54fa674();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_c203d54fa674 n0_node();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_5cb0869ae772" *)
module switch_node_5cb0869ae772();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_0 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_5cb0869ae772 n0_leaf();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_13b44b9054b7" *)
module switch_node_13b44b9054b7();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_13b44b9054b7 n0_spine();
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

(* rt_kind = "row", rt_spec = "node_0f1c0edcbcaf" *)
module row_node_0f1c0edcbcaf #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 7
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

(* rt_kind = "row", rt_spec = "node_3aa23d9a3562" *)
module row_node_3aa23d9a3562 #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 1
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

(* rt_kind = "row", rt_spec = "node_5bd374e39af3" *)
module row_node_5bd374e39af3 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f7cf12afc3e0" *)
module plane_node_f7cf12afc3e0();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_5bd374e39af3 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_d16262740977" *)
module row_node_d16262740977 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e32a5bd22c51" *)
module plane_node_e32a5bd22c51();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_d16262740977 n0_SPINE_ROW();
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

(* rt_kind = "row", rt_spec = "node_be6e2eae6f73" *)
module row_node_be6e2eae6f73 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9e31ceb5b73f" *)
module plane_node_9e31ceb5b73f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_be6e2eae6f73 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_547d22133fab" *)
module row_node_547d22133fab #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a0b01d998cd5" *)
module plane_node_a0b01d998cd5();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_547d22133fab n0_SPINE_ROW();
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

(* rt_kind = "row", rt_spec = "node_48a912439e15" *)
module row_node_48a912439e15 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9cfade32aaa9" *)
module plane_node_9cfade32aaa9();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_48a912439e15 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_ad28609d8d6a" *)
module row_node_ad28609d8d6a #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a57b0a7f3128" *)
module plane_node_a57b0a7f3128();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_ad28609d8d6a n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_4a57bcfefd7d" *)
module row_node_4a57bcfefd7d #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f2f5e462acf6" *)
module plane_node_f2f5e462acf6();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_4a57bcfefd7d n0_SPINE_ROW();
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

(* rt_kind = "row", rt_spec = "node_4b498b5927c2" *)
module row_node_4b498b5927c2 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e38db3d16cb3" *)
module plane_node_e38db3d16cb3();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_4b498b5927c2 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_5763f0487576" *)
module hall_node_5763f0487576();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_0f1c0edcbcaf n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_3aa23d9a3562 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_bde6fff5936e n2_PLANE_0();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_8b2ef674f51c n3_PLANE_1();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_f51884a4bb0f n4_PLANE_2();
  (* rt_role = "node", rt_order = 5, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_fe2f5eb54df1 n5_PLANE_3();
  (* rt_role = "node", rt_order = 6, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_f7cf12afc3e0 n6_PLANE_4();
  (* rt_role = "node", rt_order = 7, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_e32a5bd22c51 n7_PLANE_5();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_14e445dc6ba3 n8_PLANE_6();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_9e31ceb5b73f n9_PLANE_7();
  (* rt_role = "node", rt_order = 10, rt_name = "PLANE_8", rt_count = "null" *)
  plane_node_a0b01d998cd5 n10_PLANE_8();
  (* rt_role = "node", rt_order = 11, rt_name = "PLANE_9", rt_count = "null" *)
  plane_node_7ddd1ac628ba n11_PLANE_9();
  (* rt_role = "node", rt_order = 12, rt_name = "PLANE_10", rt_count = "null" *)
  plane_node_9cfade32aaa9 n12_PLANE_10();
  (* rt_role = "node", rt_order = 13, rt_name = "PLANE_11", rt_count = "null" *)
  plane_node_a57b0a7f3128 n13_PLANE_11();
  (* rt_role = "node", rt_order = 14, rt_name = "PLANE_12", rt_count = "null" *)
  plane_node_f2f5e462acf6 n14_PLANE_12();
  (* rt_role = "node", rt_order = 15, rt_name = "PLANE_13", rt_count = "null" *)
  plane_node_9c6856ff6c84 n15_PLANE_13();
  (* rt_role = "node", rt_order = 16, rt_name = "PLANE_14", rt_count = "null" *)
  plane_node_1863566289ad n16_PLANE_14();
  (* rt_role = "node", rt_order = 17, rt_name = "PLANE_15", rt_count = "null" *)
  plane_node_e38db3d16cb3 n17_PLANE_15();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_92ab95bbe720" *)
module datacenter_node_92ab95bbe720();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_5763f0487576 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_92ab95bbe720 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
