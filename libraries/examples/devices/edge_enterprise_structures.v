// Family: devices/edge_enterprise_structures.v
// Supported dimensions: rt_structural_small_dc_hall and _datacenter take ROWS 1 or 2,
// RACKS >= 1 with 4*RACKS <= LEAF_PORTS, 1 <= UPLINKS <= LEAF_PORTS/2,
// ROWS*UPLINKS <= SPINE_PORTS, PANEL_POSITIONS >= 2*RACKS, and positive TRUNK_MM and
// UPLINK_MM. Otherwise they elaborate
// rt_error_structural_small_dc_dimensions_or_capacity. The defaults (0) fail that
// guard, so a design authors every dimension.
module rt_example_devices_edge_enterprise_structures;
    rt_structural_small_dc_datacenter #(.ROWS(1), .RACKS(2), .LEAF_PORTS(16),
        .SPINE_PORTS(16), .UPLINKS(4), .PANEL_POSITIONS(4), .TRUNK_MM(3000),
        .UPLINK_MM(10000)) datacenter();
endmodule
