// Device-independent full bipartite leaf/spine cable composition.
// Each bit is one complete 100G physical attachment in the fixture specification.
// Leaf index: (leaf*SPINES+spine)*LINKS_PER_PAIR+link.
// Spine index: (spine*LEAVES+leaf)*LINKS_PER_PAIR+link.
module rt_leaf_spine_links #(
    parameter LEAVES = 0, SPINES = 0, LINKS_PER_PAIR = 0, LENGTH_MM = 0
)(
    inout wire [LEAVES*SPINES*LINKS_PER_PAIR-1:0] leaf_ports,
    inout wire [LEAVES*SPINES*LINKS_PER_PAIR-1:0] spine_ports
);
    genvar leaf, spine, link;
    generate
        if (LEAVES <= 0 || SPINES <= 0 || LINKS_PER_PAIR <= 0 || LENGTH_MM <= 0) begin : invalid
            rt_error_positive_explicit_parameters_required fail();
        end else begin : valid
            for (leaf=0; leaf<LEAVES; leaf=leaf+1) begin : leaves
                for (spine=0; spine<SPINES; spine=spine+1) begin : spines
                    for (link=0; link<LINKS_PER_PAIR; link=link+1) begin : links
                        rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                            .a(leaf_ports[(leaf*SPINES+spine)*LINKS_PER_PAIR+link]),
                            .b(spine_ports[(spine*LEAVES+leaf)*LINKS_PER_PAIR+link]));
                    end
                end
            end
        end
    endgenerate
endmodule
