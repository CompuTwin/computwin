// Configured logical groups, not a physical core/DIMM inventory.
(* blackbox, rt_spec="configured.numa.cpu-group.v1" *) module rt_numa_cpu_group; endmodule
(* blackbox, rt_spec="configured.numa.memory-group.v1" *) module rt_numa_memory_group; endmodule
(* blackbox, rt_spec="configured.numa.nic.v1" *) module rt_numa_nic(inout wire fabric); endmodule

module rt_numa_components(inout wire fabric);
    rt_numa_cpu_group cpu_a(), cpu_b(), cpu_c(), cpu_d(), cpu_e(), cpu_f(), cpu_g(), cpu_h();
    rt_numa_memory_group memory_a(), memory_b(), memory_c(), memory_d(), memory_e(), memory_f(), memory_g(), memory_h();
    rt_numa_nic nic(.fabric(fabric));
endmodule
