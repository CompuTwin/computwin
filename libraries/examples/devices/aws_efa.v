// Family: devices/aws_efa.v
// Supported dimensions: port widths follow PANEL_COMPUTERS, POSITIONS. The family
// declares no rt_error_* guard, so elaboration rejects no parameter value. COMPUTERS,
// LENGTH_MM, ROW_ORDINAL do not change any port width. The example instantiates the
// family's top-level modules with their authored defaults.
module rt_example_devices_aws_efa;
    rt_efa_spine_rack u0();
endmodule
