// Family: topologies/rotating_tier.v
// Supported dimensions: SOURCES, DESTINATIONS, LINKS_PER_SOURCE and
// PORTS_PER_DESTINATION are at least 1, otherwise
// rt_error_invalid_rotating_tier_dimensions. Each destination must have
// enough ports for the links rotated onto it, otherwise
// rt_error_rotating_tier_port_capacity. The module instantiates no cable.
module rt_example_topologies_rotating_tier;
    wire [5:0] source_side, destination_side;
    rt_rotating_tier_ports #(.SOURCES(3), .DESTINATIONS(2), .LINKS_PER_SOURCE(2),
        .PORTS_PER_DESTINATION(3)) mapper(
        .source_side(source_side), .destination_side(destination_side));
endmodule
