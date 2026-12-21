// Family: topologies/illustrative_gpu_rack.v
// Supported dimensions: as topologies/rack.v, with rt_illustrative_gpu_computer
// servers: 1 <= SERVER_COUNT <= 8 and 0 <= GPU_SERVER_COUNT <= SERVER_COUNT,
// otherwise rt_error_rack_population_out_of_range.
module rt_example_topologies_illustrative_gpu_rack;
    wire [7:0] uplinks;
    rt_illustrative_gpu_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(2)) rack(.uplinks(uplinks));
endmodule
