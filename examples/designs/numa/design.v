// Two configured sockets, four NUMA domains per socket; no OEM wiring claim.
(* rt_spec="configured.numa.contiguous.v1" *)
module rt_numa_host(inout wire uplink);
    rt_numa_components hardware(.fabric(uplink));
endmodule

module design;
    wire fabric;
    rt_numa_host host(.uplink(fabric));
endmodule
