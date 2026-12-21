// Family: devices/nvidia_gb200_single_hall_devices.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_nvidia_gb200_single_hall_devices;
    rt_gb200sh_nvswitch_tray u0();
    rt_gb200sh_incidence u1();
    rt_gb200sh_compute_panel u2();
    rt_gb200sh_leaf_panel u3();
    rt_gb200sh_leaf u4();
    rt_gb200sh_spine u5();
    rt_gb200sh_computer u6();
endmodule
