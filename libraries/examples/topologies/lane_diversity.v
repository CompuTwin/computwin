// Family: topologies/lane_diversity.v
// Supported dimensions: RACKS is 1 to 4 for rt_single_trunk_hall and
// rt_single_trunk_datacenter, otherwise
// rt_error_single_trunk_racks_must_fit_original_row. Each rack holds 16
// computers. The hall adds (RACKS+1)/2 spine racks of 32 ports each.
module rt_example_topologies_lane_diversity;
    rt_single_trunk_datacenter #(.RACKS(2)) datacenter();
endmodule
