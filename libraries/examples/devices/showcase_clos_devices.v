// Family: devices/showcase_clos_devices.v
// Supported dimensions: rt_scl_compute_rack needs NODES >= 1 and NODES*NICS <= PANEL,
// otherwise rt_error_showcase_clos_compute_rack_population. rt_scl_leaf_rack needs
// 1 <= COUNT <= min(PANEL, PORTS), otherwise
// rt_error_showcase_clos_leaf_endpoint_capacity. Computer, switch and panel widths
// follow NICS, PORTS and POSITIONS. SYSTEM selects the configured original's
// specifications.
module rt_example_devices_showcase_clos_devices;
    rt_scl_compute_rack #(.SYSTEM(0), .NODES(8), .NICS(1), .PANEL(8), .PATCH_MM(1000)) compute();
    rt_scl_leaf_rack #(.SYSTEM(0), .PORTS(64), .PANEL(32), .COUNT(16), .DROP_MM(1000)) leaf();
    rt_scl_spine_rack #(.SYSTEM(0), .PORTS(64)) spine();
endmodule
