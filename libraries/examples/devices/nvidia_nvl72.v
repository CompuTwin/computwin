// Family: devices/nvidia_nvl72.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. The example instantiates the family's
// top-level modules with their authored defaults.
module rt_example_devices_nvidia_nvl72;
    rt_gb200_compute_tray u0();
    rt_gb300_compute_tray u1();
    rt_gb200_switch_tray u2();
    rt_gb300_switch_tray u3();
endmodule
