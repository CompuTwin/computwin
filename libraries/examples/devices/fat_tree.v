// Family: devices/fat_tree.v
// Supported dimensions: fixed. Every port width is a literal in its declaration, and
// the family declares no rt_error_* guard. LENGTH_MM does not change any port width.
// The example instantiates the family's top-level modules with their authored
// defaults.
module rt_example_devices_fat_tree;
    rt_ft_computer_rack u0();
    rt_ft_leaf_rack u1();
    rt_ft_spine_rack u2();
    rt_ft_core_rack u3();
endmodule
