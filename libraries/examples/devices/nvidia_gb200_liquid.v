// Family: devices/nvidia_gb200_liquid.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_nvidia_gb200_liquid;
    rt_gb200l_node u0();
    rt_gb200l_leaf u1();
    rt_gb200l_spine u2();
    rt_gb200l_panel_mpo8_8 u3();
    rt_gb200l_panel_mpo8_256 u4();
    rt_gb200l_panel_mpo24_36 u5();
    rt_gb200l_panel_mpo24_18 u6();
endmodule
