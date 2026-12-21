// Family: topologies/edge_enterprise.v
// Supported dimensions: rt_small_dc_decimal_permutation takes COUNT >= 1
// positions FIRST, FIRST+STEP, ... and has no guard.
// rt_small_dc_endpoint_trunks takes RACKS four-computer racks alternating between
// two leaves; it has no guard, so callers pass RACKS >= 1 and a positive
// LENGTH_MM. rt_small_dc_rotated_uplinks needs positive LEAVES, SPINES, UPLINKS
// and LENGTH_MM, UPLINKS divisible by SPINES, and LEAVES*(UPLINKS/SPINES) <=
// SPINE_PORTS, otherwise rt_error_small_dc_uplink_dimensions_or_capacity.
module rt_example_topologies_edge_enterprise;
    wire [7:0] endpoints, leaves;
    wire [3:0] leaf_up;
    wire [3:0] spine_ports;
    rt_small_dc_endpoint_trunks #(.RACKS(2), .LENGTH_MM(3000)) trunks(
        .endpoints(endpoints), .leaves(leaves));
    rt_small_dc_rotated_uplinks #(.LEAVES(2), .SPINES(2), .UPLINKS(2), .SPINE_PORTS(2),
        .LENGTH_MM(10000)) uplinks(.leaves(leaf_up), .spines(spine_ports));
endmodule
