// Family: topologies/clos.v
// Supported dimensions: K is even and at least 2; H = K/2 is derived, and
// overriding it with any other value is rejected. 1 <= PODS <= K.
// LOCAL_LENGTH_MM and FABRIC_LENGTH_MM are positive. Each of the four
// attachment vectors has PODS*H*H bits. Anything else elaborates
// rt_error_invalid_clos_dimensions_or_length.
module rt_example_topologies_clos;
    wire [7:0] edge_up, agg_down, agg_up, core_down;
    rt_clos_links #(.K(4), .PODS(2), .LOCAL_LENGTH_MM(3000), .FABRIC_LENGTH_MM(15000)) fabric(
        .edge_up(edge_up), .agg_down(agg_down), .agg_up(agg_up), .core_down(core_down));
endmodule
