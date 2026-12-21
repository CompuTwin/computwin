// A configured two-tier topology, with actual pin budgets and physical cables.
// Conditional undefined rt_error_* modules are the existing native library
// convention for reporting a violated compile-time invariant to the elaborator.
module negative_two_tier #(
    parameter LEAF_ID="leaf", SPINE_ID="spine",
    parameter signed [63:0] LEAVES=4, SPINES=2, LEAF_PORTS=32, SPINE_PORTS=64,
    parameter signed [63:0] ENDPOINTS=16, OVERSUB_NUM=1, OVERSUB_DEN=1
)();
    localparam DOWN = (OVERSUB_DEN>0 && OVERSUB_NUM>=OVERSUB_DEN)
        ? (LEAF_PORTS*OVERSUB_NUM)/(OVERSUB_NUM+OVERSUB_DEN) : 0;
    localparam UP = LEAF_PORTS-DOWN;
    localparam VIOLATION = LEAF_ID==SPINE_ID ? 1
        : (OVERSUB_DEN<=0 || OVERSUB_NUM<OVERSUB_DEN) ? 2
        : ENDPOINTS<=0 ? 3
        : (LEAVES<=0 || SPINES<=0 || DOWN<=0 || UP<=0 || UP%SPINES!=0) ? 4
        : LEAVES*UP > SPINES*SPINE_PORTS ? 5
        : ENDPOINTS > LEAVES*DOWN ? 6 : 0;
    genvar endpoint,leaf,spine,uplink;
    generate
        if (VIOLATION==1) begin: duplicate_identity
            rt_error_duplicate_tier_identity fail();
        end
        if (VIOLATION==2) begin: invalid_ratio
            rt_error_oversubscription_must_be_at_least_one fail();
        end
        if (VIOLATION==3) begin: missing_endpoints
            rt_error_endpoint_count_must_be_positive fail();
        end
        if (VIOLATION==4) begin: invalid_partition
            rt_error_positive_integral_two_tier_port_partition_required fail();
        end
        if (VIOLATION==5) begin: insufficient_spines
            rt_error_insufficient_spine_port_capacity fail();
        end
        if (VIOLATION==6) begin: insufficient_leaves
            rt_error_insufficient_leaf_endpoint_capacity fail();
        end
        if (VIOLATION==0) begin: valid
            wire [ENDPOINTS-1:0] endpoint_ports;
            wire [LEAVES*LEAF_PORTS-1:0] leaf_ports;
            wire [SPINES*SPINE_PORTS-1:0] spine_ports;
            for (leaf=0;leaf<LEAVES;leaf=leaf+1) begin: leaves
                negative_leaf #(.PORTS(LEAF_PORTS)) device(.p(leaf_ports[leaf*LEAF_PORTS+:LEAF_PORTS]));
            end
            for (spine=0;spine<SPINES;spine=spine+1) begin: spines
                negative_spine #(.PORTS(SPINE_PORTS)) device(.p(spine_ports[spine*SPINE_PORTS+:SPINE_PORTS]));
            end
            for (endpoint=0;endpoint<ENDPOINTS;endpoint=endpoint+1) begin: hosts
                negative_server device(.p(endpoint_ports[endpoint]));
                negative_fiber #(.LENGTH_MM(1000)) cable(.a(endpoint_ports[endpoint]),
                    .b(leaf_ports[(endpoint%LEAVES)*LEAF_PORTS+endpoint/LEAVES]));
            end
            for (leaf=0;leaf<LEAVES;leaf=leaf+1) begin: source_leaves
                for (uplink=0;uplink<UP;uplink=uplink+1) begin: uplinks
                    negative_fiber #(.LENGTH_MM(6000)) cable(
                        .a(leaf_ports[leaf*LEAF_PORTS+DOWN+uplink]),
                        .b(spine_ports[(uplink%SPINES)*SPINE_PORTS+leaf*(UP/SPINES)+uplink/SPINES]));
                end
            end
        end
    endgenerate
endmodule
