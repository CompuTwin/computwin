// Family: topologies/leaf_spine.v
// Supported dimensions: LEAVES, SPINES, LINKS_PER_PAIR and LENGTH_MM are all
// required and positive. Both vectors have LEAVES*SPINES*LINKS_PER_PAIR bits.
// Anything else elaborates rt_error_positive_explicit_parameters_required.
module rt_example_topologies_leaf_spine;
    wire [3:0] leaf_ports, spine_ports;
    rt_leaf_spine_links #(.LEAVES(2), .SPINES(2), .LINKS_PER_PAIR(1), .LENGTH_MM(8000)) fabric(
        .leaf_ports(leaf_ports), .spine_ports(spine_ports));
endmodule
