// Configured translation of examples/reference/nvidia/gb200-nvl72/nvl72_16plane_merged_core.
// Dimensions are the original's generated CLOS population; no vendor SKU claim.
module design #(parameter ROWS=1,RACKS=8,LEAF_RACKS=4,LEAVES=5,
    POSITIONS=290,UPLINKS=58,SPINES=3,TRUNK_MM=4000,UPLINK_MM=10000);
    rt_gb200r_datacenter #(.PRODUCT(4),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .LEAVES(LEAVES),.POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
