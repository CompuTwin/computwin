// Family: topologies/nvidia_gb200_single_hall_fabric.v
// Supported dimensions: exactly ROWS=1 and RACKS=10, the original evidence; any
// other value elaborates
// rt_error_gb200_single_hall_dimensions_outside_original_evidence. TRUNK_MM (6000)
// and UPLINK_MM (15000) are cable lengths. Rack and row port widths are fixed.
module rt_example_topologies_nvidia_gb200_single_hall_fabric;
    rt_gb200sh_datacenter #(.ROWS(1), .RACKS(10)) datacenter();
endmodule
