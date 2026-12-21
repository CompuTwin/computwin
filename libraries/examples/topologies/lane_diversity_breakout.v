// Family: topologies/lane_diversity_breakout.v
// Supported dimensions: RACKS is 1 to 4 (default 4) on rt_breakout_hall and
// rt_breakout_datacenter, otherwise rt_error_breakout_racks_must_fit_original_row.
// Row uplinks are RACKS*32 bits and each plane carries RACKS*16 bits.
module rt_example_topologies_lane_diversity_breakout;
    rt_breakout_datacenter #(.RACKS(2)) datacenter();
endmodule
