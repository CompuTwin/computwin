// Family: topologies/full_bipartite.v
// Supported dimensions: LEFT and RIGHT are positive; both vectors have
// LEFT*RIGHT bits, and left[g*RIGHT+s] aliases right[s*LEFT+g]. The module
// instantiates no cable. Non-positive dimensions elaborate
// rt_error_full_bipartite_dimensions_must_be_positive.
module rt_example_topologies_full_bipartite;
    wire [5:0] left, right;
    rt_full_bipartite_ports #(.LEFT(2), .RIGHT(3)) transpose(.left(left), .right(right));
endmodule
