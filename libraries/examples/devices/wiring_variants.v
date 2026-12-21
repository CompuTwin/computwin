// Family: devices/wiring_variants.v
// Supported dimensions: port widths follow ACTIVE_DOWN. The family declares no
// rt_error_* guard, so elaboration rejects no parameter value. BASE, LEAF_INDEX,
// LEAVES, PERMUTATION, PORTS do not change any port width. The example instantiates
// the family's top-level modules with their authored defaults.
module rt_example_devices_wiring_variants;
    rt_variant_dedicated_datacenter u0();
    rt_variant_permuted_datacenter u1();
endmodule
