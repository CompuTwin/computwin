// Family: devices/onboarding_elevation.v
// Supported dimensions: ROWS is 1 or 2 (default 2) on rt_onboarding_elevation_hall
// and rt_onboarding_elevation_datacenter, otherwise
// rt_error_onboarding_rows_must_be_one_or_two. PANEL_ROTATION selects the compute
// rack's panel rotation and does not change any port width.
module rt_example_devices_onboarding_elevation;
    rt_onboarding_elevation_datacenter #(.ROWS(1)) datacenter();
endmodule
