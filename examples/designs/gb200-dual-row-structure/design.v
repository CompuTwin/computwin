// Configured translation of examples/reference/nvidia/gb200-nvl72/nvl72_32plane_dual_row.
// Dimensions are the original's generated CLOS population; no vendor SKU claim.
module design #(parameter ROWS=2,RACKS=7,LEAF_RACKS=2,LEAVES=8,
    POSITIONS=504,UPLINKS=63,SPINES=4,TRUNK_MM=6000,UPLINK_MM=15000);
    rt_gb200r_datacenter #(.PRODUCT(1),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .LEAVES(LEAVES),.POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
