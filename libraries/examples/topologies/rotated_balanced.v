// Family: topologies/rotated_balanced.v
// Supported dimensions: OWNERS, PORTS and LENGTH_MM are positive, otherwise
// rt_error_positive_explicit_parameters_required. Both vectors have
// OWNERS*PORTS bits, and PORTS need not be divisible by OWNERS.
module rt_example_topologies_rotated_balanced;
    wire [5:0] source_ports, destination_ports;
    rt_rotated_balanced_links #(.OWNERS(2), .PORTS(3), .LENGTH_MM(6000)) fabric(
        .source_ports(source_ports), .destination_ports(destination_ports));
endmodule
