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
    parameter COUNT_0 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "blade{i}", rt_count = "integer", rt_index = i *)
    tray_node_fe4d61fc16d3 n0_blade();
  end
endmodule

(* rt_kind = "compute", rt_spec = "node_4c5b0aaf8f5b" *)
module compute_node_4c5b0aaf8f5b();
endmodule

(* rt_kind = "switch", rt_spec = "node_00054b4a698d" *)
module switch_node_00054b4a698d();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "torus_blade", rt_spec = "tray_templates/torus_blade" *)
module tray_torus_blade();
  (* rt_role = "node", rt_order = 0, rt_name = "cpu", rt_count = "null" *)
  compute_node_4c5b0aaf8f5b n0_cpu();
  (* rt_role = "node", rt_order = 1, rt_name = "router", rt_count = "null" *)
  switch_node_00054b4a698d n1_router();
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_77646f164671" *)
module row_node_77646f164671 #(
    parameter COUNT_0 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_dab1ff1eaaf5" *)
module row_node_dab1ff1eaaf5 #(
    parameter COUNT_0 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_7ea13134f4b9" *)
module hall_node_7ea13134f4b9 #(
    parameter COUNT_0 = 63
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_77646f164671 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_63", rt_count = "null" *)
  row_node_dab1ff1eaaf5 n1_ROW_63();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_4982e73200dd" *)
module datacenter_node_4982e73200dd();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_7ea13134f4b9 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_4982e73200dd n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  tray_torus_blade definition_1();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "endpoint-to-torus-node", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/cpu.compute", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/router.switch" *)
  rt_wiring_rule wiring_0();
  (* rt_role = "connection", rt_spec = "connection_1", rt_order = 1, rt_name = "torus-links", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/router.switch", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/router.switch" *)
  rt_wiring_rule wiring_1();
endmodule
