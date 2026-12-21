// Family: topologies/lane_diversity_800g.v
// Supported dimensions: PRODUCT is 0 to 3: 0 = 8x LC duplex, 1 = 2x MPO8,
// 2 = 1x MPO16, 3 = 2x MPO8 with planes 0-3 and 4-7 in two leaf rows
// (rt_lane800_split_datacenter). Any other value elaborates
// rt_error_lane800_product_must_be_0_to_3 in rt_lane800_compute_rack. The topology
// is fixed at one computer with eight lanes to eight planes. rt_lane800_leaf_row
// keeps plane identity FIRST + index over COUNT planes.
module rt_example_topologies_lane_diversity_800g;
    rt_lane800_datacenter #(.PRODUCT(1)) mpo8();
    rt_lane800_split_datacenter #(.PRODUCT(3)) split();
endmodule
