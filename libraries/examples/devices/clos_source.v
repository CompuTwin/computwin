// Family: devices/clos_source.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. INDEX, LENGTH_MM, PLANE_ORDINAL do not
// change any port width. The example instantiates the family's top-level modules with
// their authored defaults.
module rt_example_devices_clos_source;
    rt_clos_source_datacenter u0();
    rt_clos_structure_panel16 u1();
    rt_clos_structure_datacenter u2();
endmodule
