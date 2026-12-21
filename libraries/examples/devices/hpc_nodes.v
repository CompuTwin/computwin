// Family: devices/hpc_nodes.v
// Supported dimensions: one fixed node per wrapper, with no shape parameters.
// Instantiate each node separately to keep every device's inventory under its owner.
module rt_example_devices_hpc_nodes;
    rt_frontier_node frontier();
    rt_lumig_node lumi_g();
    rt_aurora_node aurora();
    rt_el_capitan_node el_capitan();
    rt_alps_node alps();
    rt_summit_node summit();
    rt_jaguar_node jaguar();
    rt_cm5_vector_node cm5();
endmodule
