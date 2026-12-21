// Family: devices/lane_diversity_fanout.v
// Supported dimensions: computer and compute-panel widths follow NICS (NICS and
// NICS*16 ports), and rt_fanout_nic_major_order permutes NICS*16 ports NIC-major.
// Leaf, spine and leaf-panel widths are fixed at 64 and 32. The family declares no
// rt_error_* guard: PRODUCT 1 binds the 200G cross-row specifications and every
// other value the 100G fanout specifications, without rejection.
module rt_example_devices_lane_diversity_fanout;
    rt_fanout_compute_rack #(.PRODUCT(0), .NICS(16)) compute();
    rt_fanout_leaf_rack #(.PRODUCT(0)) leaf();
    rt_fanout_spine_rack #(.PRODUCT(0)) spine();
endmodule
