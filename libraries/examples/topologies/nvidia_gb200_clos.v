// Family: topologies/nvidia_gb200_clos.v
// Supported dimensions: rt_gb200r_hall and _datacenter are authored with PRODUCT
// 0 to 4 (PRODUCT itself is not range-checked) and require ROWS >= 1 and 1 <= RACKS with RACKS*36 <= 999. They also require LEAF_RACKS <= 16,
// LEAF_RACKS*LEAVES divisible by 4, RACKS*36 <= (LEAF_RACKS*LEAVES/4)*64 and
// UPLINKS <= 64. Otherwise they elaborate
// rt_error_gb200_dimensions_exceed_authored_leaf_capacity. The aria 800G variant
// (rt_gb200r_aria_*, PRODUCT 5) requires ROWS=1, RACKS*36 <= LEAVES*DOWNLINKS,
// DOWNLINKS and UPLINKS <= 64, LEAVES*UPLINKS <= POSITIONS <= 1000 and
// LEAVES*UPLINKS <= SPINES*128. Otherwise it elaborates
// rt_error_gb200_aria_dimensions_outside_original_evidence. The example uses the
// gb200-16rack original and the aria defaults.
module rt_example_topologies_nvidia_gb200_clos;
    rt_gb200r_datacenter #(.PRODUCT(3), .ROWS(2), .RACKS(8), .LEAF_RACKS(3), .LEAVES(8),
        .POSITIONS(384), .UPLINKS(48), .SPINES(8), .TRUNK_MM(5000), .UPLINK_MM(15000))
        sixteen_rack();
    rt_gb200r_aria_datacenter aria();
endmodule
