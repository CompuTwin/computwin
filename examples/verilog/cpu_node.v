// Translation of examples/templates/cpu-node.yaml.
// NUMA membership is configuration metadata, not an invented physical link.
module cpu_node;
    cpu_lab Lab();
endmodule

(* rt_kind = "datacenter" *) module cpu_lab;
    cpu_rack FillIn();
endmodule

(* rt_kind = "rack" *) module cpu_rack;
    cpu_tray machine();
endmodule

(* rt_kind = "tray" *) module cpu_tray;
    wire nic;
    cpu_host host(.nic(nic));
endmodule

(* rt_kind = "compute", rt_port_prefix = "nic" *)
module cpu_host #(parameter HEIGHT_U = 1) (inout wire nic);
    (* rt_internal_kind = "cpu", rt_domain = "domain_a", rt_socket = "socket_a" *) rt_component cpu_a();
    (* rt_internal_kind = "cpu", rt_domain = "domain_b", rt_socket = "socket_a" *) rt_component cpu_b();
    (* rt_internal_kind = "cpu", rt_domain = "domain_c", rt_socket = "socket_a" *) rt_component cpu_c();
    (* rt_internal_kind = "cpu", rt_domain = "domain_d", rt_socket = "socket_a" *) rt_component cpu_d();
    (* rt_internal_kind = "cpu", rt_domain = "domain_e", rt_socket = "socket_b" *) rt_component cpu_e();
    (* rt_internal_kind = "cpu", rt_domain = "domain_f", rt_socket = "socket_b" *) rt_component cpu_f();
    (* rt_internal_kind = "cpu", rt_domain = "domain_g", rt_socket = "socket_b" *) rt_component cpu_g();
    (* rt_internal_kind = "cpu", rt_domain = "domain_h", rt_socket = "socket_b" *) rt_component cpu_h();
    (* rt_internal_kind = "memory", rt_domain = "domain_a", rt_socket = "socket_a" *) rt_component memory_a();
    (* rt_internal_kind = "memory", rt_domain = "domain_b", rt_socket = "socket_a" *) rt_component memory_b();
    (* rt_internal_kind = "memory", rt_domain = "domain_c", rt_socket = "socket_a" *) rt_component memory_c();
    (* rt_internal_kind = "memory", rt_domain = "domain_d", rt_socket = "socket_a" *) rt_component memory_d();
    (* rt_internal_kind = "memory", rt_domain = "domain_e", rt_socket = "socket_b" *) rt_component memory_e();
    (* rt_internal_kind = "memory", rt_domain = "domain_f", rt_socket = "socket_b" *) rt_component memory_f();
    (* rt_internal_kind = "memory", rt_domain = "domain_g", rt_socket = "socket_b" *) rt_component memory_g();
    (* rt_internal_kind = "memory", rt_domain = "domain_h", rt_socket = "socket_b" *) rt_component memory_h();
    (* rt_name = "nic" *) rt_nic nic_device(.fabric(nic));
endmodule
