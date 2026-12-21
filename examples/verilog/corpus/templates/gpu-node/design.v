// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "tray", rt_spec = "node_96af8348e2a3" *)
module tray_node_96af8348e2a3();
  (* rt_role = "tray_template" *)
  tray_gpu contents();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "gpu_rack", rt_spec = "templates/gpu_rack" *)
module template_gpu_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "node0", rt_count = "absent" *)
  tray_node_96af8348e2a3 n0_node0();
  (* rt_role = "node", rt_order = 1, rt_name = "node1", rt_count = "absent" *)
  tray_node_96af8348e2a3 n1_node1();
endmodule

(* rt_kind = "compute", rt_spec = "node_826cef5f417c" *)
module compute_node_826cef5f417c();
endmodule

(* rt_role = "definition", rt_collection = "tray_templates", rt_key = "gpu", rt_spec = "tray_templates/gpu" *)
module tray_gpu();
  (* rt_role = "node", rt_order = 0, rt_name = "accelerator", rt_count = "absent" *)
  compute_node_826cef5f417c n0_accelerator();
endmodule

(* rt_kind = "rack", rt_spec = "node_5e907000b3fe" *)
module rack_node_5e907000b3fe();
  (* rt_role = "template" *)
  template_gpu_rack contents();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_36b887523747" *)
module datacenter_node_36b887523747();
  (* rt_role = "node", rt_order = 0, rt_name = "FillIn", rt_count = "absent" *)
  rack_node_5e907000b3fe n0_FillIn();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "Lab", rt_count = "absent" *)
  datacenter_node_36b887523747 n0_Lab();
  (* rt_role = "definition" *)
  template_gpu_rack definition_0();
  (* rt_role = "definition" *)
  tray_gpu definition_1();
endmodule
