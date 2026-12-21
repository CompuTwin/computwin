// Family: devices/wiring_patterns.v
// Supported dimensions: port widths follow ACTIVE, NICS, PORTS, POSITIONS. The family
// declares no rt_error_* guard, so elaboration rejects no parameter value. FIRST,
// LENGTH_MM, ORDINAL_BASE, PAIRING_PER_NIC, PLANE, PLANE_ORDINAL, STEP do not change
// any port width. The example instantiates the family's top-level modules with their
// authored defaults.
module rt_example_devices_wiring_patterns;
    rt_wp_mpo_datacenter u0();
endmodule
