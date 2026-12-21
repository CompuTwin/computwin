// Family: topologies/meta_f16.v
// Supported dimensions: rt_meta_f16_row takes LEAF_RACKS 1 to 16, otherwise
// rt_error_meta_f16_leaf_population; its uplink vector is LEAF_RACKS*512 bits.
// The spine row, plane, hall and datacenter are fixed (2048-bit planes).
module rt_example_topologies_meta_f16;
    rt_meta_f16_datacenter datacenter();
endmodule
