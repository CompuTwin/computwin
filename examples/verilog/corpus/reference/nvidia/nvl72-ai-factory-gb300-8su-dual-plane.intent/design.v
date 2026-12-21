// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_e96b972f0372" *)
module compute_node_e96b972f0372();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_14d008204a04" *)
module nv_switch_node_14d008204a04();
endmodule

(* rt_kind = "compute", rt_spec = "node_d9da7ef2911e" *)
module compute_node_d9da7ef2911e();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 9,
    parameter COUNT_2 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gb300_nvl_compute_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_e96b972f0372 n0_gb300_nvl_compute_tray_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "gb300_nvlink_switch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_14d008204a04 n1_gb300_nvlink_switch_tray_s1_();
  end
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "gb300_nvl_compute_tray_s2_{i}", rt_count = "integer", rt_index = i *)
    compute_node_d9da7ef2911e n2_gb300_nvl_compute_tray_s2_();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_434bd94c8e48" *)
module switch_node_434bd94c8e48();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_434bd94c8e48 n0_leaf();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_c37feccb4392" *)
module switch_node_c37feccb4392();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_c37feccb4392 n0_spine();
  end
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

(* rt_kind = "rack", rt_spec = "node_f05a036b1ac1" *)
module rack_node_f05a036b1ac1();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_c3d7b8d6b15f" *)
module row_node_c3d7b8d6b15f #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_f05a036b1ac1 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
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

(* rt_kind = "hall", rt_spec = "node_1a794aa765d0" *)
module hall_node_1a794aa765d0 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_370ca4e416f1 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_ROW", rt_count = "null" *)
  row_node_c3d7b8d6b15f n1_LEAF_ROW();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_8b2ef674f51c n2_PLANE_0();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_f51884a4bb0f n3_PLANE_1();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_f7b7847a2cd1" *)
module datacenter_node_f7b7847a2cd1();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_1a794aa765d0 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_f7b7847a2cd1 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
