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

(* rt_kind = "patch_panel", rt_spec = "node_4ba7842b9901" *)
module patch_panel_node_4ba7842b9901();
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
  (* rt_role = "node", rt_order = 3, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_4ba7842b9901 n3_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_71401ff0ac69" *)
module switch_node_71401ff0ac69();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "core{i}", rt_count = "integer", rt_index = i *)
    switch_node_71401ff0ac69 n0_core();
  end
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_b3c0e0d4e816" *)
module patch_panel_node_b3c0e0d4e816();
endmodule

(* rt_kind = "switch", rt_spec = "node_83071067d354" *)
module switch_node_83071067d354();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_1 = 5
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_b3c0e0d4e816 n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_83071067d354 n1_leaf();
  end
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

(* rt_kind = "row", rt_spec = "node_326e62004f1f" *)
module row_node_326e62004f1f #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 4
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
endmodule

(* rt_kind = "rack", rt_spec = "node_dd32ab03b1fb" *)
module rack_node_dd32ab03b1fb();
  (* rt_role = "template" *)
  template_core_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_24905b798737" *)
module row_node_24905b798737 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_863df925e5c7" *)
module plane_node_863df925e5c7();
  (* rt_role = "node", rt_order = 0, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_24905b798737 n0_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_ca0d2f2fe3f0" *)
module row_node_ca0d2f2fe3f0 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_88fc705d00c4" *)
module plane_node_88fc705d00c4();
  (* rt_role = "node", rt_order = 0, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_ca0d2f2fe3f0 n0_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_876e4dbd0925" *)
module row_node_876e4dbd0925 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_63217a1280ca" *)
module plane_node_63217a1280ca();
  (* rt_role = "node", rt_order = 0, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_876e4dbd0925 n0_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c1a025f9306f" *)
module row_node_c1a025f9306f #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_1a98acfa74b6" *)
module plane_node_1a98acfa74b6();
  (* rt_role = "node", rt_order = 0, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_c1a025f9306f n0_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_e2604ddfbc57" *)
module hall_node_e2604ddfbc57 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_326e62004f1f n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_863df925e5c7 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_88fc705d00c4 n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_63217a1280ca n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_1a98acfa74b6 n4_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_7f4cd7b6d2f8" *)
module datacenter_node_7f4cd7b6d2f8();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_e2604ddfbc57 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_7f4cd7b6d2f8 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
endmodule
