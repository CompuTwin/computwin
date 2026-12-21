// Exact configured source: examples/edge/edge_modular_90kw.intent.yaml
module design #(parameter ROWS=2);
    rt_small_dc_datacenter #(.ROWS(ROWS),.RACKS(6),.LEAF_PORTS(24),
        .SPINE_PORTS(32),.TRUNK_MM(7000),.UPLINK_MM(30000)) DC();
endmodule
