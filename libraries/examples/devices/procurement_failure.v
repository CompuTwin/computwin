// Family: devices/procurement_failure.v
// Supported dimensions: port widths follow COMPUTERS, DOWN, NICS, PORTS, POSITIONS.
// The family declares no rt_error_* guard, so elaboration rejects no parameter value.
// BASE, INDEX, PATCH_MM, PLANE_ORDINAL do not change any port width. The example
// instantiates the family's top-level modules with their authored defaults.
module rt_example_devices_procurement_failure;
    rt_failure_datacenter u0();
    rt_procurement_datacenter u1();
endmodule
