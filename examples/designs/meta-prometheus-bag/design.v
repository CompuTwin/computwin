// Scaled experiment on two building fabrics with equal GPU-facing bandwidth.
// SPREAD=0 puts all four inter-building circuits on the matching remote BAG.
// SPREAD=1 sends one to each remote BAG. Both use the same sixteen circuits.
module design #(parameter SPREAD=1);
    if (SPREAD!=0 && SPREAD!=1) begin: invalid
        rt_error_bag_spread_must_be_binary bad();
    end
    meta_pair #(.SPREAD(SPREAD)) study();
endmodule

module meta_pair #(parameter SPREAD=1);
    wire [15:0] a, b;
    meta_building #(.ARIEL(1)) west(.wan(a));
    meta_building #(.ARIEL(0)) east(.wan(b));
    genvar p, k;
    generate
        for (p=0; p<4; p=p+1) begin: local_bag
            for (k=0; k<4; k=k+1) begin: paths
                meta_800g #(.LENGTH_MM(20000000)) regional(
                    .a(a[p*4+k]), .b(b[SPREAD ? k*4+p : p*4+k]));
            end
        end
    endgenerate
endmodule

(* rt_spec="prometheus.building.v1" *)
module meta_building #(parameter ARIEL=1)(inout wire [15:0] wan);
    localparam PORTS=ARIEL ? 144 : 72;
    wire [PORTS-1:0] host, leaf;
    wire [71:0] up, down;
    wire [15:0] east_west, to_spines;
    genvar i, l, s, k, p;
    generate
        if (ARIEL) begin: catalina
            ariel_rack first(.nic(host[71:0])), second(.nic(host[143:72]));
            for (i=0; i<144; i=i+1) begin: drops
                meta_400g #(.LENGTH_MM(15000)) patch(.a(host[i]), .b(leaf[(i%4)*36+i/4]));
            end
        end else begin: clemente
            clemente_rack single(.nic(host));
            for (i=0; i<72; i=i+1) begin: drops
                meta_800g #(.LENGTH_MM(15000)) patch(.a(host[i]), .b(leaf[(i%4)*18+i/4]));
            end
        end
        // Each leaf faces 14.4 Tb/s of compute, with nine 800G links to each spine.
        for (l=0; l<4; l=l+1) begin: leaf_cables
            for (s=0; s<2; s=s+1) begin: spines
                for (k=0; k<9; k=k+1) begin: links
                    meta_800g #(.LENGTH_MM(5000)) isl(
                        .a(up[l*18+s*9+k]), .b(down[s*36+l*9+k]));
                end
            end
        end
        // Each spine sends two links to each of four backend aggregation switches.
        for (s=0; s<2; s=s+1) begin: spine_cables
            for (p=0; p<4; p=p+1) begin: bags
                for (k=0; k<2; k=k+1) begin: links
                    meta_800g #(.LENGTH_MM(5000)) north(
                        .a(east_west[s*8+p*2+k]), .b(to_spines[p*4+s*2+k]));
                end
            end
        end
        for (l=0; l<4; l=l+1) begin: leaves
            if (ARIEL) begin: dual
                meta_leaf_400 sw(.host(leaf[l*36+:36]), .up(up[l*18+:18]));
            end else begin: native
                meta_leaf_800 sw(.host(leaf[l*18+:18]), .up(up[l*18+:18]));
            end
        end
        for (s=0; s<2; s=s+1) begin: spines
            meta_spine sw(.leaf(down[s*36+:36]), .bag(east_west[s*8+:8]));
        end
        for (p=0; p<4; p=p+1) begin: aggregation
            meta_bag sw(.local_side(to_spines[p*4+:4]), .remote_side(wan[p*4+:4]));
        end
    endgenerate
endmodule
