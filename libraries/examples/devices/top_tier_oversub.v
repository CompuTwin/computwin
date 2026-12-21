// Family: devices/top_tier_oversub.v
// Supported dimensions: port widths follow COMPUTERS, NICS. The family declares no
// rt_error_* guard, so elaboration rejects no parameter value. The example
// instantiates the family's top-level modules with their authored defaults.
module rt_example_devices_top_tier_oversub;
    rt_top_tier_datacenter u0();
endmodule
