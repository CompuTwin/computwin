// The default preserves the configured comparison. The adjacent
// design-population.json selects the population described in README.md.
// Switch placement, patching and cable stock stay configured.
module design #(parameter COMPUTERS=10624, GROUPS=128, SWITCHES=32, LINKS_PER_PAIR=2);
    rt_sdf_datacenter #(.SYSTEM(1),.GROUPS(GROUPS),.SWITCHES(SWITCHES),
        .LINKS_PER_PAIR(LINKS_PER_PAIR),
        .COMPUTERS(COMPUTERS),.NODES_PER_RACK(8),.NICS(8),.COMPUTE_PANEL(64),.PORTS(64),
        .SWITCH_PANEL(64),.LOCAL_MM(2000),.GLOBAL_MM(10000),.PATCH_MM(1000),.TRUNK_MM(3000),
        .DROP_MM(1000)) DC();
endmodule
