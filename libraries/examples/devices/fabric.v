// Family: devices/fabric.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_fabric;
    rt_server u0();
    rt_leaf16 u1();
    rt_spine16 u2();
endmodule
