// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "tray", rt_spec = "node_e29fdcc5c034" *)
module tray_node_e29fdcc5c034();
  (* rt_role = "tray_template" *)
  tray_machine contents();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "machine_rack", rt_spec = "templates/machine_rack" *)
module template_machine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "machine", rt_count = "absent" *)
  tray_node_e29fdcc5c034 n0_machine();
endmodule

(* rt_kind = "switch", rt_spec = "node_f04f99fcac5e" *)
module switch_node_f04f99fcac5e();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "network_rack", rt_spec = "templates/network_rack" *)
module template_network_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "leaf", rt_count = "absent" *)
  switch_node_f04f99fcac5e n0_leaf();
endmodule

(* rt_kind = "compute", rt_spec = "node_826cef5f417c" *)
module compute_node_826cef5f417c();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "machine", rt_spec = "tray_templates/machine" *)
module tray_machine();
  (* rt_role = "node", rt_order = 0, rt_name = "host", rt_count = "absent" *)
  compute_node_826cef5f417c n0_host();
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_6c167b68db12" *)
module rack_node_6c167b68db12();
  (* rt_role = "template" *)
  template_machine_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_30ef3e71377b" *)
module rack_node_30ef3e71377b();
  (* rt_role = "template" *)
  template_machine_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_6d2cc1d58be6" *)
module rack_node_6d2cc1d58be6();
  (* rt_role = "template" *)
  template_network_rack contents();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_4dbdb1ce2ab2" *)
module datacenter_node_4dbdb1ce2ab2();
  (* rt_role = "node", rt_order = 0, rt_name = "A", rt_count = "absent" *)
  rack_node_6c167b68db12 n0_A();
  (* rt_role = "node", rt_order = 1, rt_name = "B", rt_count = "absent" *)
  rack_node_30ef3e71377b n1_B();
  (* rt_role = "node", rt_order = 2, rt_name = "N", rt_count = "absent" *)
  rack_node_6d2cc1d58be6 n2_N();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "Lab", rt_count = "absent" *)
  datacenter_node_4dbdb1ce2ab2 n0_Lab();
  (* rt_role = "definition" *)
  template_machine_rack definition_0();
  (* rt_role = "definition" *)
  template_network_rack definition_1();
  (* rt_role = "definition" *)
  tray_machine definition_2();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "host-uplinks", rt_pattern = "round_robin", rt_from = "Lab/*/machine/host.compute", rt_to = "Lab/N/leaf.switch" *)
  rt_wiring_rule wiring_0();
endmodule
