// Family: devices/a100_brownfield.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. GLOBAL_RACK, PLANE_ORDINAL, ROW do not
// change any port width. The example instantiates the family's top-level modules with
// their authored defaults.
module rt_example_devices_a100_brownfield;
    rt_a100_datacenter u0();
endmodule
