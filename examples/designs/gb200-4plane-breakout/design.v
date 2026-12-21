// Configured translation of examples/reference/nvidia/gb200-nvl72/nvl72_4plane_breakout.
// Dimensions are the original's generated CLOS population; no vendor SKU claim.
module design #(parameter ROWS=2,RACKS=7,LEAF_RACKS=2,LEAVES=8,
    POSITIONS=504,UPLINKS=63,SPINES=4,TRUNK_MM=3000,UPLINK_MM=6000);
    rt_gb200r_datacenter #(.PRODUCT(2),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .LEAVES(LEAVES),.POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
