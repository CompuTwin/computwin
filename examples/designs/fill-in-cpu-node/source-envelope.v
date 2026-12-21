// Source-envelope entrypoint: the fill-in CPU host inside the original's authored
// display envelope (Lab datacenter, 4U FillIn rack at the origin, 1U machine tray
// and host slot), carried as configured source facts, not hardware facts.
(* rt_spec="configured.fill-in.cpu-node.source-envelope.v1" *)
module rt_fill_in_cpu_node_source(inout wire uplink);
    rt_fill_in_cpu_group cpu_a(), cpu_b(), cpu_c(), cpu_d(), cpu_e(), cpu_f(), cpu_g(), cpu_h();
    rt_fill_in_memory_group memory_a(), memory_b(), memory_c(), memory_d(), memory_e(), memory_f(), memory_g(), memory_h();
    rt_fill_in_nic nic(.fabric(uplink));
endmodule
(* rt_spec="configured.fill-in.cpu-node.source-envelope.tray.v1" *)
module fill_in_source_machine;
    wire fabric;
    rt_fill_in_cpu_node_source host(.uplink(fabric));
endmodule
(* rt_spec="configured.fill-in.cpu-node.source-envelope.rack.v1" *)
module fill_in_source_rack;
    fill_in_source_machine machine();
endmodule
(* rt_spec="configured.fill-in.cpu-node.source-envelope.datacenter.v1" *)
module fill_in_source_lab;
    fill_in_source_rack FillIn();
endmodule
module source_envelope;
    fill_in_source_lab Lab();
endmodule
