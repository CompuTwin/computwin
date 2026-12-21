// Family: devices/opg256_full_devices.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_opg256_full_devices;
    rt_opg_full_compute_rack u0();
    rt_opg_full_leaf_rack u1();
    rt_opg_full_fe_leaf_rack u2();
    rt_opg_full_spine_rack u3();
endmodule
