// Configured translation of examples/reference/nvidia/gb200-nvl72/ai_pod_960kw.
// Dimensions are the original's generated CLOS population; no vendor SKU claim.
module design #(parameter ROWS=2,RACKS=7,LEAF_RACKS=2,LEAVES=8,
    POSITIONS=504,UPLINKS=63,SPINES=4,TRUNK_MM=10000,UPLINK_MM=24000);
    rt_gb200r_datacenter #(.PRODUCT(0),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .LEAVES(LEAVES),.POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
