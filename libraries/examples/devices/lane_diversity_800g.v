// Family: devices/lane_diversity_800g.v
// Supported dimensions: PRODUCT is 0 to 3, otherwise rt_lane800_compute_rack
// elaborates rt_error_lane800_product_must_be_0_to_3. The rack derives FACES from
// PRODUCT (8, 2, 1 or 2) and LANES = 8 / FACES; rt_lane800_patch carries LANES lane
// routes per face (one shared failure segment). Every other port width is fixed.
module rt_example_devices_lane_diversity_800g;
    rt_lane800_compute_rack #(.PRODUCT(2)) compute();
    rt_lane800_leaf_rack #(.PRODUCT(2)) leaf();
    rt_lane800_spine_rack #(.PRODUCT(2)) spine();
endmodule
