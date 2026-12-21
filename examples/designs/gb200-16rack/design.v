// Configured translation of examples/reference/nvidia/gb200-nvl72/gb200_nvl72_16rack.
// Dimensions are the original's generated CLOS population; no vendor SKU claim.
module design #(parameter ROWS=2,RACKS=8,LEAF_RACKS=3,LEAVES=8,
    POSITIONS=384,UPLINKS=48,SPINES=8,TRUNK_MM=5000,UPLINK_MM=15000);
    rt_gb200r_datacenter #(.PRODUCT(3),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .LEAVES(LEAVES),.POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
