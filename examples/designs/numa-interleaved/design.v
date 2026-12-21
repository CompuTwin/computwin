// Authored sensitivity variant: alternate domain labels between sockets.
(* rt_spec="configured.numa.interleaved.v1" *)
module rt_interleaved_numa_host(inout wire uplink);
    rt_numa_components hardware(.fabric(uplink));
endmodule

module design;
    wire fabric;
    rt_interleaved_numa_host host(.uplink(fabric));
endmodule
