// Family: devices/nvidia_gb300_factory.v
// Supported dimensions: rt_gb300_factory_leaf_rack takes LEAVES 4, 8 or 16,
// otherwise rt_error_gb300_factory_leaf_rack_population. rt_gb300_factory_spine_rack
// takes (SPINES, DOWN) of (2, 72), (4, 72) or (6, 96), otherwise
// rt_error_gb300_factory_spine_rack_population. Device port widths are fixed.
module rt_example_devices_nvidia_gb300_factory;
    rt_gb300_factory_compute_rack compute();
    rt_gb300_factory_leaf_rack #(.LEAVES(8)) leaves();
    rt_gb300_factory_spine_rack #(.SPINES(4), .DOWN(72)) spines();
endmodule
