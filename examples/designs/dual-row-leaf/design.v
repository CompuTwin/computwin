// Two rows reuse the configured small-datacenter modules and explicit wiring.
module design #(parameter ROWS=2);
    rt_small_dc_datacenter #(.ROWS(ROWS),.RACKS(4),.LEAF_PORTS(32),
        .SPINE_PORTS(32),.TRUNK_MM(2000),.UPLINK_MM(30000)) DC();
endmodule
