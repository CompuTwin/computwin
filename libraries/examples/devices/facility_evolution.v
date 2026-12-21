// Family: devices/facility_evolution.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LEAF_INDEX, LENGTH_MM, RACK_INDEX do not
// change any port width. The example instantiates the family's top-level modules with
// their authored defaults.
module rt_example_devices_facility_evolution;
    rt_facility_datacenter u0();
endmodule
