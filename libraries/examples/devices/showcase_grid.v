// Family: devices/showcase_grid.v
// Supported dimensions: each hall builds a D0 x D1 x D2 torus of NODES = D0*D1*D2
// routers and needs RACKS_PER_ROW >= 1.
// T3E and BG/L need NODES divisible by 32 (32-blade racks), otherwise
// rt_error_t3e_population_must_fill_32_blade_racks or
// rt_error_bgl_population_must_fill_32_blade_racks.
// Jaguar needs NODES divisible by 48 and 1 <= ENDPOINTS <= NODES, otherwise
// rt_error_jaguar_population_must_fill_48_blade_racks; a rack holds at most 48
// endpoints (rt_error_jaguar_rack_endpoints_exceed_blades).
// Fugaku needs whole 48-node shelves with NODES % 384 equal to 0 or 192 (one
// final half rack), otherwise
// rt_error_fugaku_population_must_fill_whole_racks_or_one_half_rack.
// The examples are small tori inside these bounds; the authored originals keep
// the hall defaults.
module rt_example_devices_showcase_grid;
    rt_t3e_datacenter #(.D0(4), .D1(4), .D2(2), .RACKS_PER_ROW(1)) t3e();
    rt_bgl_datacenter #(.D0(4), .D1(4), .D2(2), .RACKS_PER_ROW(1)) bgl();
    rt_jaguar_datacenter #(.D0(4), .D1(4), .D2(3), .ENDPOINTS(48), .RACKS_PER_ROW(1)) jaguar();
    rt_fugaku_datacenter #(.D0(4), .D1(4), .D2(12), .RACKS_PER_ROW(1)) fugaku();
endmodule
