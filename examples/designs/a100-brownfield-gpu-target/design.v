module design #(parameter GPU_TARGET=256);
 localparam GPUS_PER_COMPUTER=8, COMPUTERS_PER_RACK=4;
 localparam RACKS=GPU_TARGET/(GPUS_PER_COMPUTER*COMPUTERS_PER_RACK);
 rt_a100_scaling_datacenter #(.RACKS(RACKS),.RACKS_PER_ROW(4),.LEAF_RACKS(1),.TRUNK_MM(16000)) DC();
endmodule
