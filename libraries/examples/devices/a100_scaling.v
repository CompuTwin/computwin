// Family: devices/a100_scaling.v
// Supported dimensions: rt_a100_scaling_hall and _datacenter take RACKS (default 8)
// four-computer racks in RACKS/RACKS_PER_ROW rows (default 4 per row), LEAF_RACKS
// leaf racks (default 1) with ACTIVE = RACKS*4/LEAF_RACKS downlinks each, and eight
// planes of 64 spine ports. RACKS must divide by RACKS_PER_ROW, RACKS*4 by
// LEAF_RACKS, ACTIVE must be at most 32 (each leaf's uplinks are ports 32..63) and
// RACKS*4 at most 64; any other population elaborates
// rt_error_a100_scaling_population_outside_hall. The example uses the authored
// defaults.
module rt_example_devices_a100_scaling;
    rt_a100_scaling_datacenter #(.RACKS(8), .RACKS_PER_ROW(4), .LEAF_RACKS(1)) datacenter();
endmodule
