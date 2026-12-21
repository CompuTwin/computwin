// Full 16-endpoint topology of the pinned top-tier-ratio source.
// The source top-tier ratio is nonbinding; these wires preserve actual expansion.
module rt_top_tier_trunks #(parameter COMPUTERS=2,NICS=1)(
    inout wire [4*COMPUTERS*NICS-1:0] endpoints,leaves
);
    wire [4*COMPUTERS*NICS-1:0] ordered_endpoints,ordered_leaves;
    genvar r,n,l,c;
    for(r=0;r<4;r=r+1) begin:racks
        for(n=0;n<NICS;n=n+1) begin:planes
            rt_small_dc_decimal_permutation #(.FIRST(r*COMPUTERS),.COUNT(COMPUTERS)) order(
                .logical_ports(ordered_endpoints[(r*NICS+n)*COMPUTERS+:COMPUTERS]),
                .physical_ports(endpoints[(r*NICS+n)*COMPUTERS+:COMPUTERS]));
        end
    end
    for(n=0;n<NICS;n=n+1) begin:planes
        for(l=0;l<4;l=l+1) begin:leaves_i
            rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(4),.COUNT(COMPUTERS)) order(
                .logical_ports(ordered_leaves[(n*4+l)*COMPUTERS+:COMPUTERS]),
                .physical_ports(leaves[(n*4+l)*COMPUTERS+:COMPUTERS]));
        end
        for(c=0;c<4*COMPUTERS;c=c+1) begin:computers
            rt_small_dc_fiber #(.LENGTH_MM(3000)) trunk(
                .a(ordered_endpoints[(c/COMPUTERS*NICS+n)*COMPUTERS+c%COMPUTERS]),
                .b(ordered_leaves[(n*4+c%4)*COMPUTERS+c/4]));
        end
    end
endmodule

// Composition bound to spec `configured.eval.row.v1` instantiating
// rt_eval_compute_rack, rt_eval_leaf_rack, rt_top_tier_trunks. Ports: inout [15:0] up.
(* rt_spec="configured.eval.row.v1" *)
module rt_top_tier_row(inout wire [15:0] up);
    wire [15:0] endpoints,down;
    genvar r,l;
    for(r=0;r<4;r=r+1) begin:racks
        rt_eval_compute_rack #(.COMPUTERS(4),.BASE(r*4),.PATCH_MM(1000)) rack(.p(endpoints[r*4+:4]));
    end
    for(l=0;l<4;l=l+1) begin:leaves
        rt_eval_leaf_rack #(.DOWN(4),.INDEX(l),.PATCH_MM(1000)) rack(.down(down[l*4+:4]),.up(up[l*4+:4]));
    end
    rt_top_tier_trunks #(.COMPUTERS(4)) trunks(.endpoints(endpoints),.leaves(down));
endmodule
// Composition bound to spec `configured.eval.hall.v1` instantiating rt_eval_spine_row,
// rt_small_dc_rotated_uplinks, rt_top_tier_row. Ports: none.
(* rt_spec="configured.eval.hall.v1" *)
module rt_top_tier_hall;
    wire [15:0] up;
    wire [63:0] spine;
    genvar r;
    for(r=0;r<1;r=r+1) begin:rows rt_top_tier_row row(.up(up)); end
    rt_eval_spine_row spine_row(.p(spine));
    rt_small_dc_rotated_uplinks #(.LEAVES(4),.SPINES(2),.UPLINKS(4),
        .SPINE_PORTS(32),.LENGTH_MM(6000)) uplinks(.leaves(up),.spines(spine));
endmodule
// Composition bound to spec `configured.eval.datacenter.v1` instantiating
// rt_top_tier_hall. Ports: none.
(* rt_spec="configured.eval.datacenter.v1" *)
module rt_top_tier_datacenter; rt_top_tier_hall HALL(); endmodule
