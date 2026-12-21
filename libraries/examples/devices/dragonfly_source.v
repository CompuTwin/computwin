// Family: devices/dragonfly_source.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_dragonfly_source;
    rt_source_df_computer_rack u0();
    rt_source_df_router_rack u1();
endmodule
