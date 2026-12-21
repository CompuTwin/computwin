// Family: devices/meta_dsf.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM, PATCH_PANEL do not change any
// port width. The example instantiates the family's top-level modules with their
// authored defaults.
module rt_example_devices_meta_dsf;
    rt_meta_dsf_leaf_rack u0();
    rt_meta_dsf_spine_rack u1();
endmodule
