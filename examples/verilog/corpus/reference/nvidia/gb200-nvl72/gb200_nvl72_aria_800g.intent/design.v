// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_93f0caea1054" *)
module compute_node_93f0caea1054();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_6369e3b8b483" *)
module nv_switch_node_6369e3b8b483();
endmodule

(* rt_kind = "compute", rt_spec = "node_e37be5224328" *)
module compute_node_e37be5224328();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 9,
    parameter COUNT_2 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gb200_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_93f0caea1054 n0_gb200_tray_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_6369e3b8b483 n1_nvswitch_tray_s1_();
  end
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "gb200_tray_s2_{i}", rt_count = "integer", rt_index = i *)
    compute_node_e37be5224328 n2_gb200_tray_s2_();
  end
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_cdc6a66f057d" *)
module patch_panel_node_cdc6a66f057d();
endmodule

(* rt_kind = "switch", rt_spec = "node_229bd979a7b3" *)
module switch_node_229bd979a7b3();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_1 = 6
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_cdc6a66f057d n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_229bd979a7b3 n1_leaf();
  end
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_fd8e1e16350a" *)
module patch_panel_node_fd8e1e16350a();
endmodule

(* rt_kind = "switch", rt_spec = "node_e729c6569421" *)
module switch_node_e729c6569421();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_1 = 8
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_fd8e1e16350a n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_e729c6569421 n1_spine();
  end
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

(* rt_kind = "plane", rt_spec = "node_80e08ee9ec25" *)
module plane_node_80e08ee9ec25 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_33ddb70cac76" *)
module plane_node_33ddb70cac76 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_d82d8e274cff" *)
module plane_node_d82d8e274cff #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_6454b75eabd3" *)
module plane_node_6454b75eabd3 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_43ff264fd504" *)
module row_node_43ff264fd504 #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_80e08ee9ec25 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_33ddb70cac76 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_d82d8e274cff n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_6454b75eabd3 n4_LEAF_PLANE_3();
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

(* rt_kind = "hall", rt_spec = "node_f537db1b2e0d" *)
module hall_node_f537db1b2e0d #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_43ff264fd504 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_ef2a390285c0 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_bde6fff5936e n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_8b2ef674f51c n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_f51884a4bb0f n4_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_d708420c2ffd" *)
module datacenter_node_d708420c2ffd();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_f537db1b2e0d n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_d708420c2ffd n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
