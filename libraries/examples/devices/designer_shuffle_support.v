// Family: devices/designer_shuffle_support.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. The example instantiates the family's
// top-level modules with their authored defaults.
module rt_example_devices_designer_shuffle_support;
    designer_shuffle_server u0();
    designer_shuffle_patch u1();
    designer_shuffle_edge u2();
    designer_shuffle_backbone u3();
    designer_shuffle_leaf u4();
endmodule
