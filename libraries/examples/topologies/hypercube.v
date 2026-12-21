// Family: topologies/hypercube.v
// Supported dimensions: 1 <= DIMENSIONS <= 30 and positive LENGTH_MM give
// rt_error_invalid_hypercube_dimensions_or_length otherwise.
// PORTS_PER_NODE >= DIMENSIONS gives rt_error_hypercube_ports_per_node
// otherwise. The port vector has 2^DIMENSIONS*PORTS_PER_NODE bits.
module rt_example_topologies_hypercube;
    wire [7:0] ports;
    rt_hypercube_links #(.DIMENSIONS(2), .PORTS_PER_NODE(2), .LENGTH_MM(1000)) fabric(.ports(ports));
endmodule
