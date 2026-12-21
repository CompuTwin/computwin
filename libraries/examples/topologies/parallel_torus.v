// Family: topologies/parallel_torus.v
// Supported dimensions: X, Y and Z are each at least 2, with six pins per site.
// An extent of two has parallel links between the same sites on distinct pins.
module rt_example_topologies_parallel_torus(inout wire [143:0] ports);
    rt_parallel_torus #(.X(2), .Y(3), .Z(4)) grid(.ports(ports));
endmodule
