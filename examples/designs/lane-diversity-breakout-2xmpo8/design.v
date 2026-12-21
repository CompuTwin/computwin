module design #(parameter COMPUTE_RACKS=4);
    rt_breakout_datacenter #(.RACKS(COMPUTE_RACKS)) DC();
endmodule
