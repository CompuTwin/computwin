// Configured translation of examples/reference/nvidia/gb200-nvl72/gb200_nvl72_aria_800g.
// Dimensions are the original's generated population; the switch part identifier is
// carried verbatim from the original and makes no vendor product claim.
module design #(parameter RACKS=8,LEAVES=6,DOWNLINKS=48,UPLINKS=48,SPINES=8,POSITIONS=288,
    DIRECT_MM=6000,TRUNK_MM=15000);
    rt_gb200r_aria_datacenter #(.ROWS(1),.RACKS(RACKS),.LEAVES(LEAVES),.DOWNLINKS(DOWNLINKS),
        .UPLINKS(UPLINKS),.SPINES(SPINES),.POSITIONS(POSITIONS),.DIRECT_MM(DIRECT_MM),
        .TRUNK_MM(TRUNK_MM)) DC();
endmodule
