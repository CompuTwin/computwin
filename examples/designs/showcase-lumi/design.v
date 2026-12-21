// The default preserves the configured comparison. The adjacent
// design-population.json selects the population described in README.md.
// Switch placement, patching and cable stock stay configured.
module design #(parameter COMPUTERS=2978, GROUPS=24, SWITCHES=32, LINKS_PER_PAIR=4, REMAINDER_TO_LAST=0);
    rt_sdf_datacenter #(.SYSTEM(4),.GROUPS(GROUPS),.SWITCHES(SWITCHES),
        .LINKS_PER_PAIR(LINKS_PER_PAIR),
        .REMAINDER_TO_LAST(REMAINDER_TO_LAST),
        .COMPUTERS(COMPUTERS),.NODES_PER_RACK(8),.NICS(4),.COMPUTE_PANEL(32),.PORTS(64),
        .SWITCH_PANEL(64),.LOCAL_MM(2000),.GLOBAL_MM(10000),.PATCH_MM(1000),.TRUNK_MM(3000),
        .DROP_MM(1000)) DC();
endmodule
