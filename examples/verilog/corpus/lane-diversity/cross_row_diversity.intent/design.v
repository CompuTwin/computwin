// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_a207047fbbf5" *)
module compute_node_a207047fbbf5();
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
    (* rt_role = "node", rt_order = 0, rt_name = "diverse_compute_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_a207047fbbf5 n0_diverse_compute_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_ada7f9acfda0 n1_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_0bc46dc35356" *)
module patch_panel_node_0bc46dc35356();
endmodule

(* rt_kind = "switch", rt_spec = "node_0a899e79210c" *)
module switch_node_0a899e79210c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_0bc46dc35356 n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_0a899e79210c n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_d062a7300101" *)
module switch_node_d062a7300101();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_d062a7300101 n0_spine();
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

(* rt_kind = "row", rt_spec = "node_ad3f6d786cf5" *)
module row_node_ad3f6d786cf5 #(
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

(* rt_kind = "row", rt_spec = "node_46c44af73ea5" *)
module row_node_46c44af73ea5 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_1d689e87ada6" *)
module plane_node_1d689e87ada6();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_46c44af73ea5 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_6cc17cbd6d00" *)
module row_node_6cc17cbd6d00 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e792cdade5dc" *)
module plane_node_e792cdade5dc();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_6cc17cbd6d00 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_b549ff784216" *)
module row_node_b549ff784216 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_b9e523172fc9" *)
module plane_node_b9e523172fc9();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_b549ff784216 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_1c99e97eb435" *)
module row_node_1c99e97eb435 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_27ebd75219e2" *)
module plane_node_27ebd75219e2();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_1c99e97eb435 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_e4d5d71e8837" *)
module row_node_e4d5d71e8837 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_00e359ca7f15" *)
module plane_node_00e359ca7f15();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_e4d5d71e8837 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_e7780d72dcf5" *)
module row_node_e7780d72dcf5 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_12db0821b885" *)
module plane_node_12db0821b885();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_e7780d72dcf5 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_aafd62b04ce2" *)
module hall_node_aafd62b04ce2 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_ad3f6d786cf5 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_8f0814e5916e n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_10398059a494 n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_1d689e87ada6 n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_e792cdade5dc n4_PLANE_3();
  (* rt_role = "node", rt_order = 5, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_b9e523172fc9 n5_PLANE_4();
  (* rt_role = "node", rt_order = 6, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_27ebd75219e2 n6_PLANE_5();
  (* rt_role = "node", rt_order = 7, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_00e359ca7f15 n7_PLANE_6();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_12db0821b885 n8_PLANE_7();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_5e842f01d30a" *)
module datacenter_node_5e842f01d30a();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_aafd62b04ce2 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_5e842f01d30a n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
