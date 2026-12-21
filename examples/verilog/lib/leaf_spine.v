// Reusable, device-independent leaf/spine cable composition.
// Each attachment is a physical port, not an electrical signal or bandwidth bit.
// Leaf-major interface: leaf_ports[leaf * SPINES * LINKS_PER_PAIR + local_port].
// Spine-major interface: spine_ports[spine * LEAVES * LINKS_PER_PAIR + local_port].
// The caller chooses devices and maps these attachments to their actual pinouts.
module rt_leaf_spine_links #(
    parameter LEAVES = 0,
    parameter SPINES = 0,
    parameter LINKS_PER_PAIR = 0,
    parameter LENGTH_MM = 0
) (
    inout wire [LEAVES*SPINES*LINKS_PER_PAIR-1:0] leaf_ports,
    inout wire [LEAVES*SPINES*LINKS_PER_PAIR-1:0] spine_ports
);
    genvar leaf, spine, link;
    generate
        // Deliberately unresolved module: hierarchy -check rejects invalid inputs.
        // No default device counts or cable lengths are inferred.
        if (LEAVES <= 0 || SPINES <= 0 || LINKS_PER_PAIR <= 0 || LENGTH_MM <= 0) begin : invalid
            rt_error_positive_leaf_spine_parameters_required invalid_parameters();
        end else begin : valid
            for (leaf = 0; leaf < LEAVES; leaf = leaf + 1) begin : leaves
                for (spine = 0; spine < SPINES; spine = spine + 1) begin : spines
                    for (link = 0; link < LINKS_PER_PAIR; link = link + 1) begin : links
                        rt_fiber #(.LENGTH_MM(LENGTH_MM), .STRANDS(2)) cable(
                            .a(leaf_ports[(leaf*SPINES+spine)*LINKS_PER_PAIR+link]),
                            .b(spine_ports[(spine*LEAVES+leaf)*LINKS_PER_PAIR+link])
                        );
                    end
                end
            end
        end
    endgenerate
endmodule
