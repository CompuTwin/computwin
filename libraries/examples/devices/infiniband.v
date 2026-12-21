// Family: devices/infiniband.v
// Supported dimensions: the 32-port family (rt_ib32_hall, rt_ib32_datacenter) takes
// only ROWS=1, CORE_TIER=0. The 64-port family (rt_ib64_*) takes ROWS 1, 2 or 4 and
// CORE_TIER 0 or 1, with the core tier only at ROWS=4. Anything else elaborates
// rt_error_invalid_ib_population_or_tier_count. Spine and core rows take COUNT
// switches of 32 or 64 ports.
module rt_example_devices_infiniband;
    rt_ib32_datacenter #(.ROWS(1), .CORE_TIER(0)) ib32();
    rt_ib64_datacenter #(.ROWS(2), .CORE_TIER(0)) ib64();
endmodule
