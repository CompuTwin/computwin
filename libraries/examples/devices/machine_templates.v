// Family: devices/machine_templates.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. The example instantiates the family's
// top-level modules with their authored defaults.
module rt_example_devices_machine_templates;
    rt_fill_in_cpu_node u0();
    rt_fill_in_compute_boundary u1();
endmodule
