// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_24d82fcafb12" *)
module compute_node_24d82fcafb12();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_24d82fcafb12 n0_node();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_8f8ee23b54a2" *)
module switch_node_8f8ee23b54a2();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "group_switch_rack", rt_spec = "templates/group_switch_rack" *)
module template_group_switch_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "group", rt_count = "null" *)
  switch_node_8f8ee23b54a2 n0_group();
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_4c7655fbec39" *)
module rack_node_4c7655fbec39();
  (* rt_role = "template" *)
  template_group_switch_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_6b58e3e56f4e" *)
module row_node_6b58e3e56f4e #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_4c7655fbec39 n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_691c30673c49" *)
module row_node_691c30673c49 #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_4c7655fbec39 n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ebae158ff7a2" *)
module row_node_ebae158ff7a2 #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_4c7655fbec39 n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b0d61ed16a15" *)
module row_node_b0d61ed16a15 #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_4c7655fbec39 n1_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_983209d800aa" *)
module hall_node_983209d800aa();
  (* rt_role = "node", rt_order = 0, rt_name = "GROUP_0", rt_count = "null" *)
  row_node_6b58e3e56f4e n0_GROUP_0();
  (* rt_role = "node", rt_order = 1, rt_name = "GROUP_1", rt_count = "null" *)
  row_node_691c30673c49 n1_GROUP_1();
  (* rt_role = "node", rt_order = 2, rt_name = "GROUP_2", rt_count = "null" *)
  row_node_ebae158ff7a2 n2_GROUP_2();
  (* rt_role = "node", rt_order = 3, rt_name = "GROUP_3", rt_count = "null" *)
  row_node_b0d61ed16a15 n3_GROUP_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_61365d6dffe4" *)
module datacenter_node_61365d6dffe4();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_983209d800aa n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_61365d6dffe4 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_group_switch_rack definition_1();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "intra-group-mesh", rt_pattern = "full_mesh", rt_from = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_0();
  (* rt_role = "connection", rt_spec = "connection_1", rt_order = 1, rt_name = "inter-group-0-1", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1();
  (* rt_role = "connection", rt_spec = "connection_2", rt_order = 2, rt_name = "inter-group-0-2", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2();
  (* rt_role = "connection", rt_spec = "connection_3", rt_order = 3, rt_name = "inter-group-0-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_3();
  (* rt_role = "connection", rt_spec = "connection_4", rt_order = 4, rt_name = "inter-group-1-2", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_4();
  (* rt_role = "connection", rt_spec = "connection_5", rt_order = 5, rt_name = "inter-group-1-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_5();
  (* rt_role = "connection", rt_spec = "connection_6", rt_order = 6, rt_name = "inter-group-2-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_6();
  (* rt_role = "connection", rt_spec = "connection_7", rt_order = 7, rt_name = "endpoint-to-group", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_*/RACK_*/*.compute", rt_to = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_7();
endmodule
