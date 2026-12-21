// Family: devices/hardware_reference.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_hardware_reference;
    rt_hardware_host_ethernet u0();
    rt_hardware_host_infiniband u1();
    rt_nvidia_sn5600_leaf u2();
    rt_nvidia_sn5600_spine u3();
    rt_nvidia_qm9700_leaf u4();
    rt_nvidia_qm9700_spine u5();
    rt_arista_7060x6_64pe_leaf u6();
    rt_arista_7060x6_64pe_spine u7();
    rt_cisco_n9364e_sg2_o_leaf u8();
    rt_cisco_n9364e_sg2_o_spine u9();
    rt_hardware_host_sn5600 u10();
endmodule
