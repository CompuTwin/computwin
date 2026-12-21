// Family: devices/cutsheet_onboarding.v
// Supported dimensions: COMPUTERS is 1 or 2 (default 2) on rt_gs06_hall and
// rt_gs06_datacenter, otherwise rt_error_gs06_computers_must_be_one_or_two. The
// rt_cutsheet_co_* and rt_cutsheet_infer_* datacenters are fixed and take no
// dimension parameter.
module rt_example_devices_cutsheet_onboarding;
    rt_gs06_datacenter #(.COMPUTERS(1)) gs06();
    rt_cutsheet_co_datacenter co();
    rt_cutsheet_infer_datacenter infer();
endmodule
