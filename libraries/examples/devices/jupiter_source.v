// Family: devices/jupiter_source.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. INDEX, LENGTH_MM, PLANE_ORDINAL do not
// change any port width. The example instantiates the family's top-level modules with
// their authored defaults.
module rt_example_devices_jupiter_source;
    rt_jupiter_source_datacenter u0();
endmodule
