// Family: topologies/dragonfly_source.v
// Supported dimensions: RACKS_PER_GROUP is 1 to 4, otherwise
// rt_error_source_dragonfly_rack_population. The group count (4), routers per
// group (4) and links per group pair (1) are fixed by the source configuration.
module rt_example_topologies_dragonfly_source;
    rt_source_df_datacenter #(.RACKS_PER_GROUP(2)) datacenter();
endmodule
