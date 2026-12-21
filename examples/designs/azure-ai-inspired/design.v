// Configured inspired example; not an actual Azure deployment specification.
module design #(parameter COMPUTE_RACKS=72);
    rt_azure_datacenter #(.RACKS(COMPUTE_RACKS)) DC();
endmodule
