// Family: devices/lane_diversity_breakout.v
// Supported dimensions: port widths follow POSITIONS, RACKS. The family declares no
// rt_error_* guard, so elaboration rejects no parameter value. LENGTH_MM, ORDINAL do
// not change any port width. The example instantiates the family's top-level modules
// with their authored defaults.
module rt_example_devices_lane_diversity_breakout;
    rt_breakout_spine_rack u0();
endmodule
