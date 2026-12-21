// Configured translation of the reference-derived DGX H100 SuperPOD intent and
// its regenerated structure: 32 nodes in two rows, eight planes, one spine each.
module design #(parameter ROWS=2, RACKS_PER_ROW=4, TRUNK_MM=8000, UPLINK_MM=30000);
    rt_dgx_superpod_datacenter #(.ROWS(ROWS),.RACKS_PER_ROW(RACKS_PER_ROW),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) DC();
endmodule
