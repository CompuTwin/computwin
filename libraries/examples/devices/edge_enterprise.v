// Family: devices/edge_enterprise.v
// Supported dimensions: rt_small_dc_hall and rt_small_dc_datacenter take ROWS 1 or 2
// and RACKS >= 1 four-computer racks, with 4*RACKS <= LEAF_PORTS,
// ROWS*2*RACKS <= SPINE_PORTS and positive TRUNK_MM and UPLINK_MM. Otherwise they
// elaborate rt_error_small_dc_dimensions_or_capacity. Most parameters default to 0,
// which fails that guard, so a design must author every dimension. Leaf, spine and
// leaf-panel widths follow PORTS and POSITIONS.
module rt_example_devices_edge_enterprise;
    rt_small_dc_datacenter #(.ROWS(2), .RACKS(2), .LEAF_PORTS(16), .SPINE_PORTS(16),
        .TRUNK_MM(3000), .UPLINK_MM(10000)) datacenter();
endmodule
