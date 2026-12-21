module design #(parameter COMPUTE_RACKS=4);
    rt_single_trunk_datacenter #(.RACKS(COMPUTE_RACKS)) DC();
endmodule
