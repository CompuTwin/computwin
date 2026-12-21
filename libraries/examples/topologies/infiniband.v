// Family: topologies/infiniband.v
// Supported dimensions: PORTS is even and at least 2; DOWN = PORTS/2 and
// LEAVES = 64/DOWN are derived, and DOWN must divide 64. ROWS, RAILS and SPINES
// are at least 1, SPINES divides DOWN and CORES >= 0. The leaf-to-spine load
// ROWS*LEAVES*DOWN/SPINES must fit DOWN (with cores) or PORTS (without). With
// cores, CORES divides DOWN and SPINES*DOWN/CORES <= PORTS. Anything else
// elaborates rt_error_invalid_ib_tier_capacity. leaf_up has ROWS*RAILS*64 bits.
module rt_example_topologies_infiniband;
    wire [63:0] leaf_up, spines, cores;
    rt_ib_tier_links #(.ROWS(1), .RAILS(1), .PORTS(64), .SPINES(1), .CORES(0)) fabric(
        .leaf_up(leaf_up), .spines(spines), .cores(cores));
endmodule
