// Configured translation of the NVIDIA NVL72 AI Factory GB300 4-SU reference-derived intent.
module design #(parameter ROWS=2, RACKS_PER_ROW=2, LEAVES_PER_RACK=8, SPINES=4, TRUNK_MM=18000);
    rt_gb300_factory_datacenter #(.ROWS(ROWS),.RACKS_PER_ROW(RACKS_PER_ROW),.LEAVES_PER_RACK(LEAVES_PER_RACK),
        .SPINES(SPINES),.TRUNK_MM(TRUNK_MM)) DC();
endmodule
