// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "tray", rt_spec = "node_9d5e6421fda5" *)
module tray_node_9d5e6421fda5();
  (* rt_role = "tray_template" *)
  tray_hpc_fugaku_shelf contents();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "blade{i}", rt_count = "integer", rt_index = i *)
    tray_node_9d5e6421fda5 n0_blade();
  end
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack_partial_192", rt_spec = "templates/compute_rack_partial_192" *)
module template_compute_rack_partial_192 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "blade{i}", rt_count = "integer", rt_index = i *)
    tray_node_9d5e6421fda5 n0_blade();
  end
endmodule

(* rt_kind = "compute", rt_spec = "node_1549959cf56c" *)
module compute_node_1549959cf56c();
endmodule

(* rt_kind = "switch", rt_spec = "node_a94145ba0cbe" *)
module switch_node_a94145ba0cbe();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "hpc:fugaku_shelf", rt_spec = "tray_templates/hpc:fugaku_shelf" *)
module tray_hpc_fugaku_shelf #(
    parameter COUNT_0 = 48,
    parameter COUNT_1 = 48
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "a64fx_{i}", rt_count = "integer", rt_index = i *)
    compute_node_1549959cf56c n0_a64fx_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "tofu_{i}", rt_count = "integer", rt_index = i *)
    switch_node_a94145ba0cbe n1_tofu_();
  end
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_a6a8a28a082e" *)
module row_node_a6a8a28a082e #(
    parameter COUNT_0 = 7
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_cdc48a94cbcc" *)
module rack_node_cdc48a94cbcc();
  (* rt_role = "template" *)
  template_compute_rack_partial_192 contents();
endmodule

(* rt_kind = "row", rt_spec = "node_10bf83ad0352" *)
module row_node_10bf83ad0352 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_6", rt_count = "null" *)
  rack_node_cdc48a94cbcc n1_RACK_6();
endmodule

(* rt_kind = "hall", rt_spec = "node_444272e9f94c" *)
module hall_node_444272e9f94c #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_a6a8a28a082e n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_4", rt_count = "null" *)
  row_node_10bf83ad0352 n1_ROW_4();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_347806a87e64" *)
module datacenter_node_347806a87e64();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_444272e9f94c n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_347806a87e64 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_compute_rack_partial_192 definition_1();
  (* rt_role = "definition" *)
  tray_hpc_fugaku_shelf definition_2();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "endpoint-to-torus-node", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/a64fx_*.compute", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/tofu_*.switch" *)
  rt_wiring_rule wiring_0();
  (* rt_role = "connection", rt_spec = "connection_1", rt_order = 1, rt_name = "torus-links", rt_pattern = "round_robin", rt_from = "DC/HALL/ROW_*/RACK_*/blade*/tofu_*.switch", rt_to = "DC/HALL/ROW_*/RACK_*/blade*/tofu_*.switch" *)
  rt_wiring_rule wiring_1();
endmodule
