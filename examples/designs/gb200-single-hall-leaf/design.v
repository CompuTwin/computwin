// Configured translation of examples/reference/nvidia/gb200-nvl72/gb200_single_hall_leaf.
// Dimensions are the original's generated 32 lane-plane CLOS population; no vendor SKU claim.
module design #(parameter ROWS=1,RACKS=10,TRUNK_MM=6000,UPLINK_MM=15000);
    rt_gb200sh_datacenter #(.ROWS(ROWS),.RACKS(RACKS),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
