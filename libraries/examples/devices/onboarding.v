// Family: devices/onboarding.v
// Supported dimensions: ROWS is 1 or 2 (default 2) on the one- and four-NIC halls
// and datacenters, otherwise rt_error_onboarding_rows_must_be_one_or_two. Device,
// rack and row port widths are fixed in their declarations.
module rt_example_devices_onboarding;
    rt_onboarding_one_datacenter #(.ROWS(1)) one();
    rt_onboarding_four_datacenter #(.ROWS(2)) four();
endmodule
