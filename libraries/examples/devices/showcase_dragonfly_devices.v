// Family: devices/showcase_dragonfly_devices.v
// Supported dimensions: rt_sdf_compute_rack needs NODES >= 1 and NODES*NICS <= PANEL,
// otherwise rt_error_showcase_dragonfly_compute_rack_population. rt_sdf_switch_rack
// needs between 1 and PANEL endpoint attachments with ENDPOINT_PORT + attachments
// <= PORTS, otherwise rt_error_showcase_dragonfly_switch_endpoint_capacity. Computer,
// switch and panel widths follow NICS, PORTS and POSITIONS. SYSTEM selects the
// original's specifications (0 Alps, 1 Aurora, 2 El Capitan, 3 Frontier, 4 LUMI).
module rt_example_devices_showcase_dragonfly_devices;
    rt_sdf_compute_rack #(.SYSTEM(0), .NODES(8), .NICS(4), .PANEL(32), .PATCH_MM(1000))
        compute();
    rt_sdf_switch_rack #(.SYSTEM(0), .PORTS(64), .PANEL(64), .ENTRIES(32), .SWITCHES(4),
        .SWITCH(0), .ENTRIES_PER_RACK(32), .ENDPOINT_PORT(40), .DROP_MM(1000)) switch_rack();
endmodule
