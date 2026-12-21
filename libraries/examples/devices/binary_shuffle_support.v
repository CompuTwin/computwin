// Family: devices/binary_shuffle_support.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. The example instantiates the family's
// top-level modules with their authored defaults.
module rt_example_devices_binary_shuffle_support;
    binary_shuffle_leaf u0();
    binary_shuffle_server u1();
    binary_shuffle_patch u2();
endmodule
