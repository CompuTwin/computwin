// Source-envelope entrypoint: the interleaved host inside the original's authored
// display envelope (Lab datacenter, 4U rack A at the origin, 1U machine tray and
// host slot), carried as configured source facts, not OEM facts.
(* rt_spec="configured.numa.interleaved.source-envelope.v1" *)
module rt_interleaved_numa_source_host(inout wire uplink);
    rt_numa_components hardware(.fabric(uplink));
endmodule
(* rt_spec="configured.numa.source-envelope.tray.v1" *)
module rt_interleaved_numa_source_tray;
    wire fabric;
    rt_interleaved_numa_source_host host(.uplink(fabric));
endmodule
(* rt_spec="configured.numa.source-envelope.rack.v1" *)
module rt_interleaved_numa_source_rack;
    rt_interleaved_numa_source_tray machine();
endmodule
(* rt_spec="configured.numa.source-envelope.datacenter.v1" *)
module rt_interleaved_numa_source_lab;
    rt_interleaved_numa_source_rack A();
endmodule
module source_envelope;
    rt_interleaved_numa_source_lab Lab();
endmodule
