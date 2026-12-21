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

(* rt_kind = "compute", rt_spec = "node_826cef5f417c" *)
module compute_node_826cef5f417c();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "machine", rt_spec = "tray_templates/machine" *)
module tray_machine();
  (* rt_role = "node", rt_order = 0, rt_name = "host", rt_count = "absent" *)
  compute_node_826cef5f417c n0_host();
endmodule

(* rt_kind = "rack", rt_spec = "node_6c167b68db12" *)
module rack_node_6c167b68db12();
  (* rt_role = "template" *)
  template_machine_rack contents();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_eb045f1d2506" *)
module datacenter_node_eb045f1d2506();
  (* rt_role = "node", rt_order = 0, rt_name = "FillIn", rt_count = "absent" *)
  rack_node_6c167b68db12 n0_FillIn();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "Lab", rt_count = "absent" *)
  datacenter_node_eb045f1d2506 n0_Lab();
  (* rt_role = "definition" *)
  template_machine_rack definition_0();
  (* rt_role = "definition" *)
  tray_machine definition_1();
endmodule
