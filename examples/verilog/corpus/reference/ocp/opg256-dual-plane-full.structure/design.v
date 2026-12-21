// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_4d91b7fad3b7" *)
module compute_node_4d91b7fad3b7();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_4d91b7fad3b7 n0_node();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_87cc0503fbc7" *)
module switch_node_87cc0503fbc7();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "leaf", rt_count = "null" *)
  switch_node_87cc0503fbc7 n0_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_ff547d0ede43" *)
module switch_node_ff547d0ede43();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_ff547d0ede43 n0_spine();
endmodule

(* rt_kind = "switch", rt_spec = "node_d1041feca9a9" *)
module switch_node_d1041feca9a9();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "fe_leaf_rack", rt_spec = "templates/fe_leaf_rack" *)
module template_fe_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "leaf", rt_count = "null" *)
  switch_node_d1041feca9a9 n0_leaf();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "fe_spine_rack", rt_spec = "templates/fe_spine_rack" *)
module template_fe_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_ff547d0ede43 n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_b00baecf4c99" *)
module rack_node_b00baecf4c99();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_d7d5952d83e3" *)
module rack_node_d7d5952d83e3();
  (* rt_role = "template" *)
  template_fe_leaf_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_4347700370cf" *)
module rack_node_4347700370cf();
  (* rt_role = "template" *)
  template_fe_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_3c4198b381bd" *)
module row_node_3c4198b381bd #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b00baecf4c99 n1_LEAF_RACK_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "fe-leaf-01", rt_count = "absent" *)
  rack_node_d7d5952d83e3 n2_fe_leaf_01();
  (* rt_role = "node", rt_order = 3, rt_name = "fe-leaf-02", rt_count = "absent" *)
  rack_node_4347700370cf n3_fe_leaf_02();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_5781d63053b6" *)
module row_node_5781d63053b6 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_7f6dab4b5bf0" *)
module plane_node_7f6dab4b5bf0();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_5781d63053b6 n0_SPINE_ROW();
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

(* rt_kind = "rack", rt_spec = "node_45baa6d3841f" *)
module rack_node_45baa6d3841f();
  (* rt_role = "template" *)
  template_fe_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_6fe14fd50387" *)
module row_node_6fe14fd50387();
  (* rt_role = "node", rt_order = 0, rt_name = "fe-spine-01", rt_count = "absent" *)
  rack_node_45baa6d3841f n0_fe_spine_01();
endmodule

(* rt_kind = "hall", rt_spec = "node_2114f14a8474" *)
module hall_node_2114f14a8474 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_3c4198b381bd n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_7f6dab4b5bf0 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_8f0814e5916e n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "FE_SPINE_ROW", rt_count = "absent" *)
  row_node_6fe14fd50387 n3_FE_SPINE_ROW();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_f791a6ef77cc" *)
module datacenter_node_f791a6ef77cc();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_2114f14a8474 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_f791a6ef77cc n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
  (* rt_role = "definition" *)
  template_fe_leaf_rack definition_3();
  (* rt_role = "definition" *)
  template_fe_spine_rack definition_4();
endmodule
