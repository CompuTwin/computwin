// Family: devices/meta_f16.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_meta_f16;
    rt_meta_f16_compute_rack u0();
    rt_meta_f16_leaf_rack u1();
    rt_meta_f16_spine_rack u2();
endmodule
