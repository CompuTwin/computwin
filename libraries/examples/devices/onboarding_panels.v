// Family: devices/onboarding_panels.v
// Supported dimensions: ROWS is 1 or 2 (default 2) on rt_onboarding_panels_hall
// and rt_onboarding_panels_datacenter, otherwise
// rt_error_onboarding_rows_must_be_one_or_two. Panels are fixed at 8 and 16 ports.
module rt_example_devices_onboarding_panels;
    rt_onboarding_panels_datacenter #(.ROWS(1)) datacenter();
endmodule
