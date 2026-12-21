// Family: devices/minimal_structured_cabling.v
// Supported dimensions: COMPUTE_RACKS is 1 or 2 (default 2) on
// rt_minimal_structured_hall and rt_minimal_structured_datacenter, otherwise
// rt_error_minimal_compute_racks_must_be_one_or_two. Device and panel port widths
// are fixed in their declarations.
module rt_example_devices_minimal_structured_cabling;
    rt_minimal_structured_datacenter #(.COMPUTE_RACKS(1)) datacenter();
endmodule
