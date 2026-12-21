// Family: topologies/nvidia_dgx_superpod_fabric.v
// Supported dimensions: exactly ROWS=2 and RACKS_PER_ROW=4, the authored
// two-by-four population; any other value elaborates
// rt_error_dgx_superpod_population_is_the_authored_two_by_four. TRUNK_MM (8000)
// and UPLINK_MM (30000) are cable lengths and do not change any port width.
module rt_example_topologies_nvidia_dgx_superpod_fabric;
    rt_dgx_superpod_datacenter #(.ROWS(2), .RACKS_PER_ROW(4)) datacenter();
endmodule
