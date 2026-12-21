// Family: topologies/nvidia_gb200_liquid_pod.v
// Supported dimensions: RACKS is 1 to 8 (default 8) on rt_gb200l_pod, otherwise
// rt_error_gb200_liquid_racks_exceed_authored_leaf_panel. Rack and row port widths
// are fixed (8, 128 and 256). The PATCH_MM, UPLINK_PATCH_MM and TRUNK_MM lengths
// do not change any port width.
module rt_example_topologies_nvidia_gb200_liquid_pod;
    rt_gb200l_pod #(.RACKS(4)) pod();
endmodule
