// Family: topologies/rack.v
// Supported dimensions: 1 <= SERVER_COUNT <= 8 and
// 0 <= GPU_SERVER_COUNT <= SERVER_COUNT, otherwise
// rt_error_rack_population_out_of_range. TOR_PROFILE is passed to both rt_tor32
// switches. The eight uplinks are ToR ports 8-11 of each switch.
module rt_example_topologies_rack;
    wire [7:0] uplinks;
    rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(1)) rack(.uplinks(uplinks));
endmodule
