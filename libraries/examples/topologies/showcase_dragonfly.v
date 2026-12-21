// Family: topologies/showcase_dragonfly.v
// Supported dimensions: rt_sdf_hall and _datacenter take GROUPS groups of SWITCHES
// routers with LINKS_PER_PAIR global links per group pair. SWITCHES must divide by
// LINKS_PER_PAIR, COMPUTERS >= GROUPS, REMAINDER_TO_LAST must be 0 or 1,
// and LOCAL_MM and GLOBAL_MM must be positive,
// otherwise rt_error_showcase_dragonfly_hall_dimensions. GROUPS < 2 elaborates
// rt_error_showcase_dragonfly_global_dimensions in the global bank. Every global
// link must fit its router's ports (rt_error_showcase_dragonfly_global_capacity),
// every group needs a node (rt_error_showcase_dragonfly_group_population), and every
// router needs at least one endpoint attachment
// (rt_error_dragonfly_panel_slots_without_attachments). SYSTEM 0-4 selects the
// Alps, Aurora, El Capitan, Frontier or LUMI specifications and is not
// range-checked; other values bind LUMI. The example is a small configuration
// inside these bounds.
module rt_example_topologies_showcase_dragonfly;
    rt_sdf_datacenter #(.SYSTEM(4), .GROUPS(3), .SWITCHES(2), .LINKS_PER_PAIR(1),
        .COMPUTERS(12), .NODES_PER_RACK(8), .NICS(4), .COMPUTE_PANEL(32), .PORTS(64),
        .SWITCH_PANEL(64), .LOCAL_MM(2000), .GLOBAL_MM(10000), .PATCH_MM(1000),
        .TRUNK_MM(3000), .DROP_MM(1000)) datacenter();
endmodule
