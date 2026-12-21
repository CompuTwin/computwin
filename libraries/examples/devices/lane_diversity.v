// Family: devices/lane_diversity.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LEAVES, LENGTH_MM, ORDINAL do not change
// any port width. The example instantiates the family's top-level modules with their
// authored defaults.
module rt_example_devices_lane_diversity;
    rt_single_trunk_spine_rack u0();
endmodule
