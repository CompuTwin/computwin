// Family: devices/mixed_height.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. INDEX, LENGTH_MM do not change any port
// width. The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_mixed_height;
    rt_mixed_ai_datacenter u0();
    rt_mixed_enterprise_datacenter u1();
endmodule
