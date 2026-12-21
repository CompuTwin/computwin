// Configured logical groups and opaque compute boundaries, not physical packages.
(* blackbox, rt_spec="configured.fill-in.cpu-group.v1" *)
module rt_fill_in_cpu_group; endmodule
// Black-box leaf cell bound to spec `configured.fill-in.memory-group.v1`. Ports: none.
(* blackbox, rt_spec="configured.fill-in.memory-group.v1" *)
module rt_fill_in_memory_group; endmodule
// Black-box leaf cell bound to spec `configured.fill-in.nic.v1`. Ports: inout fabric.
(* blackbox, rt_spec="configured.fill-in.nic.v1" *)
module rt_fill_in_nic(inout wire fabric); endmodule

// Composition bound to spec `configured.fill-in.cpu-node.v1` instantiating
// rt_fill_in_cpu_group, rt_fill_in_memory_group, rt_fill_in_nic. Ports: inout uplink.
(* rt_spec="configured.fill-in.cpu-node.v1" *)
module rt_fill_in_cpu_node(inout wire uplink);
    rt_fill_in_cpu_group cpu_a(), cpu_b(), cpu_c(), cpu_d(), cpu_e(), cpu_f(), cpu_g(), cpu_h();
    rt_fill_in_memory_group memory_a(), memory_b(), memory_c(), memory_d(), memory_e(), memory_f(), memory_g(), memory_h();
    rt_fill_in_nic nic(.fabric(uplink));
endmodule

// The source's GPU label supplies no GPU chip population, capacity or NVLink facts.
(* blackbox, rt_spec="configured.fill-in.compute-boundary.v1" *)
module rt_fill_in_compute_boundary(inout wire uplink); endmodule
