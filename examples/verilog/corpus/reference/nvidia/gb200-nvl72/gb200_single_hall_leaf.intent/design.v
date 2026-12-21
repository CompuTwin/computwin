// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_dc321f2753f2" *)
module compute_node_dc321f2753f2();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_6369e3b8b483" *)
module nv_switch_node_6369e3b8b483();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_3d925f345ff2" *)
module patch_panel_node_3d925f345ff2();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 18,
    parameter COUNT_1 = 9
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gb200_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_dc321f2753f2 n0_gb200_tray_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_6369e3b8b483 n1_nvswitch_tray_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_3d925f345ff2 n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_d3f08ab46c45" *)
module patch_panel_node_d3f08ab46c45();
endmodule

(* rt_kind = "switch", rt_spec = "node_767f7d284c81" *)
module switch_node_767f7d284c81();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_1 = 2
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_d3f08ab46c45 n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_767f7d284c81 n1_leaf();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_a132aab8042c" *)
module switch_node_a132aab8042c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_a132aab8042c n0_spine();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_0987f1e54995" *)
module rack_node_0987f1e54995();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_73c016677b44" *)
module row_node_73c016677b44 #(
    parameter COUNT_0 = 10,
    parameter COUNT_1 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_0987f1e54995 n1_LEAF_RACK_();
  end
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

(* rt_kind = "row", rt_spec = "node_86ceaa80b1d6" *)
module row_node_86ceaa80b1d6 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_c2ca462a6d31" *)
module plane_node_c2ca462a6d31();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_86ceaa80b1d6 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_70b9046db621" *)
module row_node_70b9046db621 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_c44ae2103874" *)
module plane_node_c44ae2103874();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_70b9046db621 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_b03f65e0c1e0" *)
module row_node_b03f65e0c1e0 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4a46018747f2" *)
module plane_node_4a46018747f2();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_b03f65e0c1e0 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_67e31efc727b" *)
module row_node_67e31efc727b #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_decb75c19000" *)
module plane_node_decb75c19000();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_67e31efc727b n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_d6c524b5dc4c" *)
module row_node_d6c524b5dc4c #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_741e7dd5f052" *)
module plane_node_741e7dd5f052();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_d6c524b5dc4c n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_48ce6020a778" *)
module row_node_48ce6020a778 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_49fd9906bf77" *)
module plane_node_49fd9906bf77();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_48ce6020a778 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_2876be8a2d4e" *)
module row_node_2876be8a2d4e #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9cce13f01caa" *)
module plane_node_9cce13f01caa();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2876be8a2d4e n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_00ad34426df3" *)
module row_node_00ad34426df3 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4d6bd8f1829f" *)
module plane_node_4d6bd8f1829f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_00ad34426df3 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_2cbc7b294fab" *)
module row_node_2cbc7b294fab #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a80f2d43754f" *)
module plane_node_a80f2d43754f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2cbc7b294fab n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_fd48f6a3b447" *)
module row_node_fd48f6a3b447 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_63df0ed8974e" *)
module plane_node_63df0ed8974e();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_fd48f6a3b447 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_2332fcd48643" *)
module row_node_2332fcd48643 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_6150c9e6f8ff" *)
module plane_node_6150c9e6f8ff();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2332fcd48643 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_9865622ec01c" *)
module row_node_9865622ec01c #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_53d3303b97bc" *)
module plane_node_53d3303b97bc();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_9865622ec01c n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_fb22684f7b3b" *)
module row_node_fb22684f7b3b #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_40d5ca07f9ee" *)
module plane_node_40d5ca07f9ee();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_fb22684f7b3b n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_dc6fea9e520c" *)
module row_node_dc6fea9e520c #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_651e4098877b" *)
module plane_node_651e4098877b();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_dc6fea9e520c n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_6b62cafa9d0f" *)
module row_node_6b62cafa9d0f #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e3c3ec343477" *)
module plane_node_e3c3ec343477();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_6b62cafa9d0f n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_eb6178342e68" *)
module hall_node_eb6178342e68 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_73c016677b44 n0_ROW_();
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
  (* rt_role = "node", rt_order = 17, rt_name = "PLANE_16", rt_count = "null" *)
  plane_node_e38db3d16cb3 n17_PLANE_16();
  (* rt_role = "node", rt_order = 18, rt_name = "PLANE_17", rt_count = "null" *)
  plane_node_c2ca462a6d31 n18_PLANE_17();
  (* rt_role = "node", rt_order = 19, rt_name = "PLANE_18", rt_count = "null" *)
  plane_node_c44ae2103874 n19_PLANE_18();
  (* rt_role = "node", rt_order = 20, rt_name = "PLANE_19", rt_count = "null" *)
  plane_node_4a46018747f2 n20_PLANE_19();
  (* rt_role = "node", rt_order = 21, rt_name = "PLANE_20", rt_count = "null" *)
  plane_node_decb75c19000 n21_PLANE_20();
  (* rt_role = "node", rt_order = 22, rt_name = "PLANE_21", rt_count = "null" *)
  plane_node_741e7dd5f052 n22_PLANE_21();
  (* rt_role = "node", rt_order = 23, rt_name = "PLANE_22", rt_count = "null" *)
  plane_node_49fd9906bf77 n23_PLANE_22();
  (* rt_role = "node", rt_order = 24, rt_name = "PLANE_23", rt_count = "null" *)
  plane_node_9cce13f01caa n24_PLANE_23();
  (* rt_role = "node", rt_order = 25, rt_name = "PLANE_24", rt_count = "null" *)
  plane_node_4d6bd8f1829f n25_PLANE_24();
  (* rt_role = "node", rt_order = 26, rt_name = "PLANE_25", rt_count = "null" *)
  plane_node_a80f2d43754f n26_PLANE_25();
  (* rt_role = "node", rt_order = 27, rt_name = "PLANE_26", rt_count = "null" *)
  plane_node_63df0ed8974e n27_PLANE_26();
  (* rt_role = "node", rt_order = 28, rt_name = "PLANE_27", rt_count = "null" *)
  plane_node_6150c9e6f8ff n28_PLANE_27();
  (* rt_role = "node", rt_order = 29, rt_name = "PLANE_28", rt_count = "null" *)
  plane_node_53d3303b97bc n29_PLANE_28();
  (* rt_role = "node", rt_order = 30, rt_name = "PLANE_29", rt_count = "null" *)
  plane_node_40d5ca07f9ee n30_PLANE_29();
  (* rt_role = "node", rt_order = 31, rt_name = "PLANE_30", rt_count = "null" *)
  plane_node_651e4098877b n31_PLANE_30();
  (* rt_role = "node", rt_order = 32, rt_name = "PLANE_31", rt_count = "null" *)
  plane_node_e3c3ec343477 n32_PLANE_31();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_0f4b32687a2e" *)
module datacenter_node_0f4b32687a2e();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_eb6178342e68 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_0f4b32687a2e n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
