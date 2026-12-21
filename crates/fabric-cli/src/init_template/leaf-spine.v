// A small dual-homed leaf-spine: four servers, two leaves and two spines.
//
// rt_illustrative_gpu_computer (a server with two ports), rt_leaf16, rt_spine16 and rt_fiber are
// bundled library modules; design.json names their directories and specification files with the
// bundled: prefix. `computwin library list` lists every module with its ports and parameters
// (`computwin library list server` filters); `computwin library show MODULE` shows one, with the
// specification file it needs.
//
// Each server's two ports go to the two leaves (leaf ports 0-3). Each leaf reaches each spine
// over two cables on its ports 8-11; spine ports 0-1 belong to leaf_a and 2-3 to leaf_b.
// Change counts, lengths and connections here.
module design;
    wire [15:0] leaf0, leaf1, spine0, spine1;
    wire [7:0] leaf_uplinks, spine_downlinks;
    rt_leaf16 leaf_a(.p(leaf0));
    rt_leaf16 leaf_b(.p(leaf1));
    rt_spine16 spine_a(.p(spine0));
    rt_spine16 spine_b(.p(spine1));
    assign leaf_uplinks = {leaf1[11:8], leaf0[11:8]};
    assign spine_downlinks = {spine1[3:0], spine0[3:0]};
    genvar i;
    generate for (i=0; i<4; i=i+1) begin : hosts
        wire [1:0] nic;
        rt_illustrative_gpu_computer #(.GPU_COUNT(0)) server(.uplink(nic));
        rt_fiber #(.LENGTH_MM(2000)) cable_a(.a(nic[0]),.b(leaf0[i]));
        rt_fiber #(.LENGTH_MM(2000)) cable_b(.a(nic[1]),.b(leaf1[i]));
    end endgenerate
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(8000)) fabric(
        .leaf_ports(leaf_uplinks),.spine_ports(spine_downlinks));
endmodule
