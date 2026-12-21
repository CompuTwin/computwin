// Source-envelope entrypoint: the same configured NUMA host inside the original's
// authored display envelope (Lab datacenter, 4U rack A at the origin, 1U machine
// tray and host slot). The original disclaims that envelope as synthetic display
// geometry; it is carried here as configured source facts, not OEM facts.
(* rt_spec="configured.numa.contiguous.source-envelope.v1" *)
module rt_numa_source_host(inout wire uplink);
    rt_numa_components hardware(.fabric(uplink));
endmodule
(* rt_spec="configured.numa.source-envelope.tray.v1" *)
module rt_numa_source_tray;
    wire fabric;
    rt_numa_source_host host(.uplink(fabric));
endmodule
(* rt_spec="configured.numa.source-envelope.rack.v1" *)
module rt_numa_source_rack;
    rt_numa_source_tray machine();
endmodule
(* rt_spec="configured.numa.source-envelope.datacenter.v1" *)
module rt_numa_source_lab;
    rt_numa_source_rack A();
endmodule
module source_envelope;
    rt_numa_source_lab Lab();
endmodule
