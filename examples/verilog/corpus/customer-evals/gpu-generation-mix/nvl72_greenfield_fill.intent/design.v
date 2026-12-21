// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_4648d221157f" *)
module compute_node_4648d221157f();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_e3a4085fcffc" *)
module nv_switch_node_e3a4085fcffc();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_620be18b8ed8" *)
module patch_panel_node_620be18b8ed8();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 18,
    parameter COUNT_1 = 9
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "nvl72_compute_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_4648d221157f n0_nvl72_compute_tray_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "nvl72_nvlink_switch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_e3a4085fcffc n1_nvl72_nvlink_switch_tray_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_620be18b8ed8 n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_cdc6a66f057d" *)
module patch_panel_node_cdc6a66f057d();
endmodule

(* rt_kind = "switch", rt_spec = "node_d2a0132316ae" *)
module switch_node_d2a0132316ae();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_cdc6a66f057d n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_d2a0132316ae n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_77ca573ede6f" *)
module switch_node_77ca573ede6f();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_77ca573ede6f n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_930e45fecf31" *)
module rack_node_930e45fecf31();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_cffa8fc6d2f9" *)
module row_node_cffa8fc6d2f9 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_930e45fecf31 n0_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_492c137b2089" *)
module rack_node_492c137b2089();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "plane", rt_spec = "node_dd6a7e3d032b" *)
module plane_node_dd6a7e3d032b #(
    parameter COUNT_0 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_492c137b2089 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_fcaa2e8e5eb2" *)
module plane_node_fcaa2e8e5eb2 #(
    parameter COUNT_0 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_492c137b2089 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_3aa81d128712" *)
module plane_node_3aa81d128712 #(
    parameter COUNT_0 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_492c137b2089 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_3b338276280b" *)
module plane_node_3b338276280b #(
    parameter COUNT_0 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_492c137b2089 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a92f80113465" *)
module row_node_a92f80113465();
  (* rt_role = "node", rt_order = 0, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_dd6a7e3d032b n0_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_fcaa2e8e5eb2 n1_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_3aa81d128712 n2_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_3b338276280b n3_LEAF_PLANE_3();
endmodule

(* rt_kind = "rack", rt_spec = "node_9d0852df3858" *)
module rack_node_9d0852df3858();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_34735f6c7d8f" *)
module row_node_34735f6c7d8f #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9d0852df3858 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_c46025ee7c87" *)
module plane_node_c46025ee7c87();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_34735f6c7d8f n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_28adfdd21caf" *)
module row_node_28adfdd21caf #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9d0852df3858 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e8f0c0fb0754" *)
module plane_node_e8f0c0fb0754();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_28adfdd21caf n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_8c16c9c446e6" *)
module row_node_8c16c9c446e6 #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9d0852df3858 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e374a5b4f045" *)
module plane_node_e374a5b4f045();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_8c16c9c446e6 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_df430c8fe07a" *)
module row_node_df430c8fe07a #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9d0852df3858 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_3c9de52e185a" *)
module plane_node_3c9de52e185a();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_df430c8fe07a n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_5956007f24b2" *)
module hall_node_5956007f24b2 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_cffa8fc6d2f9 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_ROW", rt_count = "null" *)
  row_node_a92f80113465 n1_LEAF_ROW();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_c46025ee7c87 n2_PLANE_0();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_e8f0c0fb0754 n3_PLANE_1();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_e374a5b4f045 n4_PLANE_2();
  (* rt_role = "node", rt_order = 5, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_3c9de52e185a n5_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_856952200e84" *)
module datacenter_node_856952200e84();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_5956007f24b2 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_856952200e84 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
