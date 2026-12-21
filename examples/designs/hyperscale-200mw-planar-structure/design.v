// Configured translation of examples/hyperscale/ai_hyperscale_200mw_planar.structure.yaml
// and its regenerated structure: four disjoint planes (one MPO8 NIC each), eight
// rows of 22 compute racks, six in-row leaf racks per plane and row, 48 spines per plane.
module design #(parameter ROWS=8,RACKS=22,LEAF_RACKS=6,UPLINKS=30,SPINES=48,TRUNK_MM=3000,UPLINK_MM=50000);
    rt_hs200_datacenter #(.PRODUCT(1),.NICS(4),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .UPLINKS(UPLINKS),.SPINES(SPINES),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
