// Explicit illustrative GPU capacity/ordinal variant; original rack-to-chip facts remain unknown.
// The two spines are outside the 42U rack. They do not consume rack slots.
module design #(parameter SERVER_COUNT=8, GPU_SERVER_COUNT=4);
    wire [7:0] tor_uplinks, spine_endpoints;
    wire [31:0] spine0,spine1;
    rt_illustrative_gpu_rack #(.SERVER_COUNT(SERVER_COUNT),.GPU_SERVER_COUNT(GPU_SERVER_COUNT)) rack(.uplinks(tor_uplinks));
    rt_spine32 spine_a(.p(spine0));
    rt_spine32 spine_b(.p(spine1));
    assign spine_endpoints={spine1[3:0],spine0[3:0]};
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(8000)) fabric(
        .leaf_ports(tor_uplinks),.spine_ports(spine_endpoints));
endmodule
