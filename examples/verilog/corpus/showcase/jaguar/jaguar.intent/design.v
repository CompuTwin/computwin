// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "tray", rt_spec = "node_fe4d61fc16d3" *)
module tray_node_fe4d61fc16d3();
  (* rt_role = "tray_template" *)
  tray_torus_blade contents();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 48
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "blade{i}", rt_count = "integer", rt_index = i *)
    tray_node_fe4d61fc16d3 n0_blade();
  end
endmodule

(* rt_kind = "tray", rt_spec = "node_6de519db6b27" *)
module tray_node_6de519db6b27();
  (* rt_role = "tray_template" *)
  tray_torus_router_blade contents();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack_endpoint_partial_16", rt_spec = "templates/compute_rack_endpoint_partial_16" *)
module template_compute_rack_endpoint_partial_16 #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "blade{i}", rt_count = "integer", rt_index = i *)
    tray_node_fe4d61fc16d3 n0_blade();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "blade16", rt_count = "null" *)
  tray_node_6de519db6b27 n1_blade16();
  (* rt_role = "node", rt_order = 2, rt_name = "blade17", rt_count = "null" *)
  tray_node_6de519db6b27 n2_blade17();
  (* rt_role = "node", rt_order = 3, rt_name = "blade18", rt_count = "null" *)
  tray_node_6de519db6b27 n3_blade18();
  (* rt_role = "node", rt_order = 4, rt_name = "blade19", rt_count = "null" *)
  tray_node_6de519db6b27 n4_blade19();
  (* rt_role = "node", rt_order = 5, rt_name = "blade20", rt_count = "null" *)
  tray_node_6de519db6b27 n5_blade20();
  (* rt_role = "node", rt_order = 6, rt_name = "blade21", rt_count = "null" *)
  tray_node_6de519db6b27 n6_blade21();
  (* rt_role = "node", rt_order = 7, rt_name = "blade22", rt_count = "null" *)
  tray_node_6de519db6b27 n7_blade22();
  (* rt_role = "node", rt_order = 8, rt_name = "blade23", rt_count = "null" *)
  tray_node_6de519db6b27 n8_blade23();
  (* rt_role = "node", rt_order = 9, rt_name = "blade24", rt_count = "null" *)
  tray_node_6de519db6b27 n9_blade24();
  (* rt_role = "node", rt_order = 10, rt_name = "blade25", rt_count = "null" *)
  tray_node_6de519db6b27 n10_blade25();
  (* rt_role = "node", rt_order = 11, rt_name = "blade26", rt_count = "null" *)
  tray_node_6de519db6b27 n11_blade26();
  (* rt_role = "node", rt_order = 12, rt_name = "blade27", rt_count = "null" *)
  tray_node_6de519db6b27 n12_blade27();
  (* rt_role = "node", rt_order = 13, rt_name = "blade28", rt_count = "null" *)
  tray_node_6de519db6b27 n13_blade28();
  (* rt_role = "node", rt_order = 14, rt_name = "blade29", rt_count = "null" *)
  tray_node_6de519db6b27 n14_blade29();
  (* rt_role = "node", rt_order = 15, rt_name = "blade30", rt_count = "null" *)
  tray_node_6de519db6b27 n15_blade30();
  (* rt_role = "node", rt_order = 16, rt_name = "blade31", rt_count = "null" *)
  tray_node_6de519db6b27 n16_blade31();
  (* rt_role = "node", rt_order = 17, rt_name = "blade32", rt_count = "null" *)
  tray_node_6de519db6b27 n17_blade32();
  (* rt_role = "node", rt_order = 18, rt_name = "blade33", rt_count = "null" *)
  tray_node_6de519db6b27 n18_blade33();
  (* rt_role = "node", rt_order = 19, rt_name = "blade34", rt_count = "null" *)
  tray_node_6de519db6b27 n19_blade34();
  (* rt_role = "node", rt_order = 20, rt_name = "blade35", rt_count = "null" *)
  tray_node_6de519db6b27 n20_blade35();
  (* rt_role = "node", rt_order = 21, rt_name = "blade36", rt_count = "null" *)
  tray_node_6de519db6b27 n21_blade36();
  (* rt_role = "node", rt_order = 22, rt_name = "blade37", rt_count = "null" *)
  tray_node_6de519db6b27 n22_blade37();
  (* rt_role = "node", rt_order = 23, rt_name = "blade38", rt_count = "null" *)
  tray_node_6de519db6b27 n23_blade38();
  (* rt_role = "node", rt_order = 24, rt_name = "blade39", rt_count = "null" *)
  tray_node_6de519db6b27 n24_blade39();
  (* rt_role = "node", rt_order = 25, rt_name = "blade40", rt_count = "null" *)
  tray_node_6de519db6b27 n25_blade40();
  (* rt_role = "node", rt_order = 26, rt_name = "blade41", rt_count = "null" *)
  tray_node_6de519db6b27 n26_blade41();
  (* rt_role = "node", rt_order = 27, rt_name = "blade42", rt_count = "null" *)
  tray_node_6de519db6b27 n27_blade42();
  (* rt_role = "node", rt_order = 28, rt_name = "blade43", rt_count = "null" *)
  tray_node_6de519db6b27 n28_blade43();
  (* rt_role = "node", rt_order = 29, rt_name = "blade44", rt_count = "null" *)
  tray_node_6de519db6b27 n29_blade44();
  (* rt_role = "node", rt_order = 30, rt_name = "blade45", rt_count = "null" *)
  tray_node_6de519db6b27 n30_blade45();
  (* rt_role = "node", rt_order = 31, rt_name = "blade46", rt_count = "null" *)
  tray_node_6de519db6b27 n31_blade46();
  (* rt_role = "node", rt_order = 32, rt_name = "blade47", rt_count = "null" *)
  tray_node_6de519db6b27 n32_blade47();
endmodule

(* rt_kind = "compute", rt_spec = "node_f9343abf428d" *)
module compute_node_f9343abf428d();
endmodule

(* rt_kind = "switch", rt_spec = "node_b78790a0265c" *)
module switch_node_b78790a0265c();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "torus_blade", rt_spec = "tray_templates/torus_blade" *)
module tray_torus_blade();
  (* rt_role = "node", rt_order = 0, rt_name = "cpu", rt_count = "null" *)
  compute_node_f9343abf428d n0_cpu();
  (* rt_role = "node", rt_order = 1, rt_name = "router", rt_count = "null" *)
  switch_node_b78790a0265c n1_router();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "torus_router_blade", rt_spec = "tray_templates/torus_router_blade" *)
module tray_torus_router_blade();
  (* rt_role = "node", rt_order = 0, rt_name = "router", rt_count = "null" *)
  switch_node_b78790a0265c n0_router();
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_604e6fc0bb5a" *)
module rack_node_604e6fc0bb5a();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_2f1579cc34cc" *)
module rack_node_2f1579cc34cc();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_49098d6211bc" *)
module rack_node_49098d6211bc();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_bd8c319918a2" *)
module rack_node_bd8c319918a2();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_a85cd4681316" *)
module rack_node_a85cd4681316();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_8aab7ecaf20e" *)
module rack_node_8aab7ecaf20e();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_e5789cadfdfb" *)
module rack_node_e5789cadfdfb();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_5e59959af8ef" *)
module rack_node_5e59959af8ef();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_4a9b2bdaf1a7" *)
module rack_node_4a9b2bdaf1a7();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_bada1d420a54" *)
module rack_node_bada1d420a54();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_59e61e0161be" *)
module rack_node_59e61e0161be();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_ab958c7e7b0a" *)
module rack_node_ab958c7e7b0a();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_9d91b6fe63ff" *)
module rack_node_9d91b6fe63ff();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_a3ff47902bc5" *)
module rack_node_a3ff47902bc5();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_18ceabe81fa3" *)
module rack_node_18ceabe81fa3();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_e25c630373e5" *)
module rack_node_e25c630373e5();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_ebdc4a3cde00" *)
module rack_node_ebdc4a3cde00();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_0b0eae1f910d" *)
module rack_node_0b0eae1f910d();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_5dc9ff21ead2" *)
module rack_node_5dc9ff21ead2();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_55925c74be49" *)
module rack_node_55925c74be49();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_196440384bf0" *)
module row_node_196440384bf0();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_981e35c8e8bb" *)
module row_node_981e35c8e8bb();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_3c7bc3d0286a" *)
module row_node_3c7bc3d0286a();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_5c09168b720b" *)
module row_node_5c09168b720b();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_b19e62eedf86" *)
module row_node_b19e62eedf86();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_85711982b9b5" *)
module row_node_85711982b9b5();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_23235a5c28d0" *)
module row_node_23235a5c28d0();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_04c1df0b351e" *)
module row_node_04c1df0b351e();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_480f1e11d4e4" *)
module row_node_480f1e11d4e4();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_a51f5349b4e7" *)
module row_node_a51f5349b4e7();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_07103dae051e" *)
module row_node_07103dae051e();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_d45a807631ab" *)
module row_node_d45a807631ab();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_7f5e62b706de" *)
module row_node_7f5e62b706de();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_556df5574b74" *)
module row_node_556df5574b74();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_472ffe7a1396" *)
module row_node_472ffe7a1396();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_db43769c393a" *)
module row_node_db43769c393a();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_10d6399722fd" *)
module row_node_10d6399722fd();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_128d8314ea4c" *)
module row_node_128d8314ea4c();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "row", rt_spec = "node_5db998f1a6ea" *)
module row_node_5db998f1a6ea();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_bada1d420a54 n9_RACK_9();
  (* rt_role = "node", rt_order = 10, rt_name = "RACK_10", rt_count = "null" *)
  rack_node_59e61e0161be n10_RACK_10();
  (* rt_role = "node", rt_order = 11, rt_name = "RACK_11", rt_count = "null" *)
  rack_node_ab958c7e7b0a n11_RACK_11();
  (* rt_role = "node", rt_order = 12, rt_name = "RACK_12", rt_count = "null" *)
  rack_node_9d91b6fe63ff n12_RACK_12();
  (* rt_role = "node", rt_order = 13, rt_name = "RACK_13", rt_count = "null" *)
  rack_node_a3ff47902bc5 n13_RACK_13();
  (* rt_role = "node", rt_order = 14, rt_name = "RACK_14", rt_count = "null" *)
  rack_node_18ceabe81fa3 n14_RACK_14();
  (* rt_role = "node", rt_order = 15, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_e25c630373e5 n15_RACK_15();
  (* rt_role = "node", rt_order = 16, rt_name = "RACK_16", rt_count = "null" *)
  rack_node_ebdc4a3cde00 n16_RACK_16();
  (* rt_role = "node", rt_order = 17, rt_name = "RACK_17", rt_count = "null" *)
  rack_node_0b0eae1f910d n17_RACK_17();
  (* rt_role = "node", rt_order = 18, rt_name = "RACK_18", rt_count = "null" *)
  rack_node_5dc9ff21ead2 n18_RACK_18();
  (* rt_role = "node", rt_order = 19, rt_name = "RACK_19", rt_count = "null" *)
  rack_node_55925c74be49 n19_RACK_19();
endmodule

(* rt_kind = "rack", rt_spec = "node_742287e943a4" *)
module rack_node_742287e943a4();
  (* rt_role = "template" *)
  template_compute_rack_endpoint_partial_16 contents();
endmodule

(* rt_kind = "row", rt_spec = "node_fa9f2432cc71" *)
module row_node_fa9f2432cc71();
  (* rt_role = "node", rt_order = 0, rt_name = "RACK_0", rt_count = "null" *)
  rack_node_604e6fc0bb5a n0_RACK_0();
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_1", rt_count = "null" *)
  rack_node_2f1579cc34cc n1_RACK_1();
  (* rt_role = "node", rt_order = 2, rt_name = "RACK_2", rt_count = "null" *)
  rack_node_49098d6211bc n2_RACK_2();
  (* rt_role = "node", rt_order = 3, rt_name = "RACK_3", rt_count = "null" *)
  rack_node_bd8c319918a2 n3_RACK_3();
  (* rt_role = "node", rt_order = 4, rt_name = "RACK_4", rt_count = "null" *)
  rack_node_a85cd4681316 n4_RACK_4();
  (* rt_role = "node", rt_order = 5, rt_name = "RACK_5", rt_count = "null" *)
  rack_node_8aab7ecaf20e n5_RACK_5();
  (* rt_role = "node", rt_order = 6, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_e5789cadfdfb n6_RACK_6();
  (* rt_role = "node", rt_order = 7, rt_name = "RACK_7", rt_count = "null" *)
  rack_node_5e59959af8ef n7_RACK_7();
  (* rt_role = "node", rt_order = 8, rt_name = "RACK_8", rt_count = "null" *)
  rack_node_4a9b2bdaf1a7 n8_RACK_8();
  (* rt_role = "node", rt_order = 9, rt_name = "RACK_9", rt_count = "null" *)
  rack_node_742287e943a4 n9_RACK_9();
endmodule

(* rt_kind = "hall", rt_spec = "node_721dfd3dc2be" *)
module hall_node_721dfd3dc2be();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_196440384bf0 n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_981e35c8e8bb n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_3c7bc3d0286a n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_5c09168b720b n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_b19e62eedf86 n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_85711982b9b5 n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_23235a5c28d0 n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_04c1df0b351e n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "ROW_8", rt_count = "null" *)
  row_node_480f1e11d4e4 n8_ROW_8();
  (* rt_role = "node", rt_order = 9, rt_name = "ROW_9", rt_count = "null" *)
  row_node_a51f5349b4e7 n9_ROW_9();
  (* rt_role = "node", rt_order = 10, rt_name = "ROW_10", rt_count = "null" *)
  row_node_07103dae051e n10_ROW_10();
  (* rt_role = "node", rt_order = 11, rt_name = "ROW_11", rt_count = "null" *)
  row_node_d45a807631ab n11_ROW_11();
  (* rt_role = "node", rt_order = 12, rt_name = "ROW_12", rt_count = "null" *)
  row_node_7f5e62b706de n12_ROW_12();
  (* rt_role = "node", rt_order = 13, rt_name = "ROW_13", rt_count = "null" *)
  row_node_556df5574b74 n13_ROW_13();
  (* rt_role = "node", rt_order = 14, rt_name = "ROW_14", rt_count = "null" *)
  row_node_472ffe7a1396 n14_ROW_14();
  (* rt_role = "node", rt_order = 15, rt_name = "ROW_15", rt_count = "null" *)
  row_node_db43769c393a n15_ROW_15();
  (* rt_role = "node", rt_order = 16, rt_name = "ROW_16", rt_count = "null" *)
  row_node_10d6399722fd n16_ROW_16();
  (* rt_role = "node", rt_order = 17, rt_name = "ROW_17", rt_count = "null" *)
  row_node_128d8314ea4c n17_ROW_17();
  (* rt_role = "node", rt_order = 18, rt_name = "ROW_18", rt_count = "null" *)
  row_node_5db998f1a6ea n18_ROW_18();
  (* rt_role = "node", rt_order = 19, rt_name = "ROW_19", rt_count = "null" *)
  row_node_fa9f2432cc71 n19_ROW_19();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_20211b41dfbf" *)
module datacenter_node_20211b41dfbf();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_721dfd3dc2be n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_20211b41dfbf n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_compute_rack_endpoint_partial_16 definition_1();
  (* rt_role = "definition" *)
  tray_torus_blade definition_2();
  (* rt_role = "definition" *)
  tray_torus_router_blade definition_3();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "endpoint-to-torus-node", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/cpu.compute", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/router.switch" *)
  rt_wiring_rule wiring_0();
  (* rt_role = "connection", rt_spec = "connection_1", rt_order = 1, rt_name = "torus-links", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/router.switch", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/router.switch" *)
  rt_wiring_rule wiring_1();
endmodule
