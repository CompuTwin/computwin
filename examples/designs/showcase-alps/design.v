// Alps original (examples/showcase/alps/alps.intent.yaml): 24 Dragonfly groups
// of 32 routers, 4 links per group pair, 2,688 computers with 4 NICs each.
// Lengths are the source-authored patch/trunk/drop and local/global cable facts.
module design #(parameter COMPUTERS=2688);
    rt_sdf_datacenter #(.SYSTEM(0),.GROUPS(24),.SWITCHES(32),.LINKS_PER_PAIR(4),
        .COMPUTERS(COMPUTERS),.NODES_PER_RACK(8),.NICS(4),.COMPUTE_PANEL(32),.PORTS(64),
        .SWITCH_PANEL(64),.LOCAL_MM(2000),.GLOBAL_MM(10000),.PATCH_MM(1000),.TRUNK_MM(3000),
        .DROP_MM(1000)) DC();
endmodule
