// Family: devices/service_machines.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. The example instantiates the family's
// top-level modules with their authored defaults.
module rt_example_devices_service_machines;
    rt_service_c_datacenter u0();
    rt_service_hdd_datacenter u1();
endmodule
