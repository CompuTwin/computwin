// Family: devices/nvidia_dgx_superpod.v
// Supported dimensions: port widths follow POSITIONS. The family declares no
// rt_error_* guard, so elaboration rejects no parameter value. FIRST_NODE, LENGTH_MM
// do not change any port width. The example instantiates the family's top-level
// modules with their authored defaults.
module rt_example_devices_nvidia_dgx_superpod;
    rt_dgx_superpod_leaf_rack u0();
    rt_dgx_superpod_spine_rack u1();
endmodule
