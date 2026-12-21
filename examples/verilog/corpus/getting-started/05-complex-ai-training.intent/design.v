// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_10bb2b5254cb" *)
module compute_node_10bb2b5254cb();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_82421f2ae70d" *)
module nv_switch_node_82421f2ae70d();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_15ac3980abd8" *)
module patch_panel_node_15ac3980abd8();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gpu_node_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_10bb2b5254cb n0_gpu_node_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1", rt_count = "null" *)
  nv_switch_node_82421f2ae70d n1_nvswitch_tray_s1();
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_15ac3980abd8 n2_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_81a414f3da8a" *)
module switch_node_81a414f3da8a();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "core", rt_count = "null" *)
  switch_node_81a414f3da8a n0_core();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_5e9b524a4121" *)
module switch_node_5e9b524a4121();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_5e9b524a4121 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_16382265709c" *)
module switch_node_16382265709c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_16382265709c n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_d988c7ff20c4" *)
module rack_node_d988c7ff20c4();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_e65a959fecdf" *)
module rack_node_e65a959fecdf();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "plane", rt_spec = "node_d59f5340ad7f" *)
module plane_node_d59f5340ad7f #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e65a959fecdf n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_807aa9ae2f62" *)
module plane_node_807aa9ae2f62 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e65a959fecdf n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_5bf961e712cf" *)
module plane_node_5bf961e712cf #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e65a959fecdf n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_ff632cb9f9ef" *)
module plane_node_ff632cb9f9ef #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e65a959fecdf n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_54340c0cd361" *)
module row_node_54340c0cd361 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_d988c7ff20c4 n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_d59f5340ad7f n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_807aa9ae2f62 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_5bf961e712cf n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_ff632cb9f9ef n4_LEAF_PLANE_3();
endmodule

(* rt_kind = "rack", rt_spec = "node_9c0f31a07d26" *)
module rack_node_9c0f31a07d26();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_ebd51d9511c4" *)
module row_node_ebd51d9511c4 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9c0f31a07d26 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_b912083ff8c8" *)
module rack_node_b912083ff8c8();
  (* rt_role = "template" *)
  template_core_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_6d160c71aec8" *)
module row_node_6d160c71aec8 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b912083ff8c8 n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_793d0019921d" *)
module plane_node_793d0019921d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_ebd51d9511c4 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_6d160c71aec8 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_015bc183f74d" *)
module row_node_015bc183f74d #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9c0f31a07d26 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_4c95ee80202d" *)
module row_node_4c95ee80202d #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b912083ff8c8 n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_8e7ef7a3487b" *)
module plane_node_8e7ef7a3487b();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_015bc183f74d n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_4c95ee80202d n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_79da0b4ccafa" *)
module row_node_79da0b4ccafa #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9c0f31a07d26 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_407f9d56ad17" *)
module row_node_407f9d56ad17 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b912083ff8c8 n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_243e4ea5c8e1" *)
module plane_node_243e4ea5c8e1();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_79da0b4ccafa n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_407f9d56ad17 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_0ee53275d3dc" *)
module row_node_0ee53275d3dc #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9c0f31a07d26 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_47ae8b9c07ca" *)
module row_node_47ae8b9c07ca #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b912083ff8c8 n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_edda21cc339c" *)
module plane_node_edda21cc339c();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_0ee53275d3dc n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_47ae8b9c07ca n1_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_3a34e0a83747" *)
module hall_node_3a34e0a83747 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_54340c0cd361 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_793d0019921d n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_8e7ef7a3487b n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_243e4ea5c8e1 n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_edda21cc339c n4_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_b98be49bb17c" *)
module datacenter_node_b98be49bb17c #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "HALL_{i}", rt_count = "integer", rt_index = i *)
    hall_node_3a34e0a83747 n0_HALL_();
  end
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_b98be49bb17c n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
  (* rt_role = "definition" *)
  template_spine_rack definition_3();
endmodule
