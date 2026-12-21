// Reusable whole-connector equipment and CLOS composition for configured demos.
// Project specifications supply exact port counts, rates and installed optics.
(* blackbox, rt_spec="configured.eval.computer.v1" *)
module rt_eval_computer #(parameter NICS=1)(inout wire [NICS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.eval.leaf.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=32.
(* blackbox, rt_spec="configured.eval.leaf.v1" *)
module rt_eval_leaf #(parameter PORTS=32)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.eval.spine.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=32.
(* blackbox, rt_spec="configured.eval.spine.v1" *)
module rt_eval_spine #(parameter PORTS=32)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.eval.compute_panel.v1`. Ports:
// inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=2.
(* blackbox, rt_spec="configured.eval.compute_panel.v1" *)
module rt_eval_compute_panel #(parameter POSITIONS=2)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.eval.leaf_panel.v1`. Ports:
// inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=2.
(* blackbox, rt_spec="configured.eval.leaf_panel.v1" *)
module rt_eval_leaf_panel #(parameter POSITIONS=2)(inout wire [POSITIONS-1:0] front,back); endmodule
// Cable instances reuse rt_small_dc_fiber from devices/edge_enterprise.v.

// Composition bound to spec `configured.eval.compute_rack.v1` instantiating
// rt_eval_compute_panel, rt_eval_computer, rt_small_dc_decimal_permutation,
// rt_small_dc_fiber. Ports: inout [COMPUTERS*NICS-1:0] p. Parameters: COMPUTERS=2,
// NICS=1, BASE=0, PATCH_MM=3000.
(* rt_spec="configured.eval.compute_rack.v1" *)
module rt_eval_compute_rack #(parameter COMPUTERS=2,NICS=1,BASE=0,PATCH_MM=3000)(
    inout wire [COMPUTERS*NICS-1:0] p
);
    wire [COMPUTERS*NICS-1:0] front,ordered_front,nic;
    rt_eval_compute_panel #(.POSITIONS(COMPUTERS*NICS)) panel(.front(front),.back(p));
    genvar n,c;
    for(n=0;n<NICS;n=n+1) begin:orders
        rt_small_dc_decimal_permutation #(.FIRST(BASE),.COUNT(COMPUTERS)) order(
            .logical_ports(ordered_front[n*COMPUTERS+:COMPUTERS]),
            .physical_ports(front[n*COMPUTERS+:COMPUTERS]));
    end
    for(c=0;c<COMPUTERS;c=c+1) begin:nodes
        rt_eval_computer #(.NICS(NICS)) node(.p(nic[c*NICS+:NICS]));
        for(n=0;n<NICS;n=n+1) begin:nics
            rt_small_dc_fiber #(.LENGTH_MM(PATCH_MM)) patch(
                .a(nic[c*NICS+n]),.b(ordered_front[n*COMPUTERS+c]));
        end
    end
endmodule
// Composition bound to spec `configured.eval.leaf_rack.v1` instantiating rt_eval_leaf,
// rt_eval_leaf_panel, rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [DOWN-1:0] down; inout up. Parameters: PORTS=32, DOWN=2, INDEX=0,
// PATCH_MM=3000.
(* rt_spec="configured.eval.leaf_rack.v1" *)
module rt_eval_leaf_rack #(parameter PORTS=32,DOWN=2,INDEX=0,PATCH_MM=3000)(
    inout wire [DOWN-1:0] down,up
);
    wire [DOWN-1:0] front,ordered;
    wire [PORTS-1:0] p;
    rt_eval_leaf_panel #(.POSITIONS(DOWN)) panel(.front(front),.back(down));
    rt_small_dc_decimal_permutation #(.FIRST(INDEX),.STEP(4),.COUNT(DOWN)) order(
        .logical_ports(ordered),.physical_ports(front));
    rt_eval_leaf #(.PORTS(PORTS)) leaf(.p(p));
    assign up=p[PORTS/2+:DOWN];
    genvar i;
    for(i=0;i<DOWN;i=i+1) begin:patches
        rt_small_dc_fiber #(.LENGTH_MM(PATCH_MM)) patch(.a(ordered[i]),.b(p[i]));
    end
endmodule
// Composition bound to spec `configured.eval.spine_rack.v1` instantiating
// rt_eval_spine. Ports: inout [PORTS-1:0] p. Parameters: PORTS=32.
(* rt_spec="configured.eval.spine_rack.v1" *)
module rt_eval_spine_rack #(parameter PORTS=32)(inout wire [PORTS-1:0] p);
    rt_eval_spine #(.PORTS(PORTS)) spine(.p(p));
endmodule
// Composition bound to spec `configured.eval.row.v1` instantiating rt_eval_spine_rack.
// Ports: inout [2*PORTS-1:0] p. Parameters: PORTS=32.
(* rt_spec="configured.eval.row.v1" *)
module rt_eval_spine_row #(parameter PORTS=32)(inout wire [2*PORTS-1:0] p);
    genvar s;
    for(s=0;s<2;s=s+1) begin:spines
        rt_eval_spine_rack #(.PORTS(PORTS)) rack(.p(p[s*PORTS+:PORTS]));
    end
endmodule
// All panel ordering is ordinary constant HDL wiring. The caller supplies four
// equal racks and four leaves per plane; no runtime YAML/callback is consulted.
module rt_eval_trunks #(parameter COMPUTERS=2,NICS=1)(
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
            rt_small_dc_fiber #(.LENGTH_MM(5000)) trunk(
                .a(ordered_endpoints[(c/COMPUTERS*NICS+n)*COMPUTERS+c%COMPUTERS]),
                .b(ordered_leaves[(n*4+c%4)*COMPUTERS+c/4]));
        end
    end
endmodule
// Composition bound to spec `configured.eval.row.v1` instantiating
// rt_eval_compute_rack, rt_eval_leaf_rack, rt_eval_trunks. Ports: inout [7:0] up.
(* rt_spec="configured.eval.row.v1" *)
module rt_failure_row(inout wire [7:0] up);
    wire [7:0] endpoints,down;
    genvar r,l;
    for(r=0;r<4;r=r+1) begin:racks
        rt_eval_compute_rack #(.BASE(r*2)) rack(.p(endpoints[r*2+:2]));
    end
    for(l=0;l<4;l=l+1) begin:leaves
        rt_eval_leaf_rack #(.INDEX(l)) rack(.down(down[l*2+:2]),.up(up[l*2+:2]));
    end
    rt_eval_trunks trunks(.endpoints(endpoints),.leaves(down));
endmodule
// Composition bound to spec `configured.eval.hall.v1` instantiating rt_eval_spine_row,
// rt_failure_row, rt_small_dc_rotated_uplinks. Ports: none.
(* rt_spec="configured.eval.hall.v1" *)
module rt_failure_hall;
    wire [7:0] up;
    wire [63:0] spine;
    genvar r;
    for(r=0;r<1;r=r+1) begin:rows rt_failure_row row(.up(up)); end
    rt_eval_spine_row spine_row(.p(spine));
    rt_small_dc_rotated_uplinks #(.LEAVES(4),.SPINES(2),.UPLINKS(2),
        .SPINE_PORTS(32),.LENGTH_MM(8000)) uplinks(.leaves(up),.spines(spine));
endmodule
// Composition bound to spec `configured.eval.datacenter.v1` instantiating
// rt_failure_hall. Ports: none.
(* rt_spec="configured.eval.datacenter.v1" *)
module rt_failure_datacenter; rt_failure_hall HALL(); endmodule

// Composition bound to spec `configured.eval.row.v1` instantiating
// rt_eval_compute_rack. Ports: inout [31:0] p.
(* rt_spec="configured.eval.row.v1" *)
module rt_procurement_compute_row(inout wire [31:0] p);
    genvar r;
    for(r=0;r<4;r=r+1) begin:racks
        rt_eval_compute_rack #(.COMPUTERS(4),.NICS(2),.BASE(r*4),.PATCH_MM(1000)) rack(.p(p[r*8+:8]));
    end
endmodule
// Composition bound to spec `configured.eval.plane.v1` instantiating rt_eval_leaf_rack.
// Ports: inout [15:0] down; inout up. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.eval.plane.v1" *)
module rt_procurement_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [15:0] down,up);
    genvar l;
    for(l=0;l<4;l=l+1) begin:leaves
        rt_eval_leaf_rack #(.PORTS(48),.DOWN(4),.INDEX(l),.PATCH_MM(1000)) rack(
            .down(down[l*4+:4]),.up(up[l*4+:4]));
    end
endmodule
// Composition bound to spec `configured.eval.row.v1` instantiating
// rt_procurement_leaf_plane. Ports: inout [31:0] down; inout up.
(* rt_spec="configured.eval.row.v1" *)
module rt_procurement_leaf_row(inout wire [31:0] down,up);
    genvar p;
    for(p=0;p<2;p=p+1) begin:planes
        rt_procurement_leaf_plane #(.PLANE_ORDINAL(p)) plane(.down(down[p*16+:16]),.up(up[p*16+:16]));
    end
endmodule
// Composition bound to spec `configured.eval.plane.v1` instantiating rt_eval_spine_row.
// Ports: inout [127:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.eval.plane.v1" *)
module rt_procurement_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [127:0] p);
    rt_eval_spine_row #(.PORTS(64)) spine_row(.p(p));
endmodule
// Composition bound to spec `configured.eval.hall.v1` instantiating rt_eval_trunks,
// rt_procurement_compute_row, rt_procurement_leaf_row, rt_procurement_spine_plane,
// rt_small_dc_rotated_uplinks. Ports: none.
(* rt_spec="configured.eval.hall.v1" *)
module rt_procurement_hall;
    wire [31:0] endpoints,down,up;
    wire [255:0] spines;
    genvar r,p;
    for(r=0;r<1;r=r+1) begin:rows rt_procurement_compute_row row(.p(endpoints)); end
    rt_procurement_leaf_row leaf_row(.down(down),.up(up));
    rt_eval_trunks #(.COMPUTERS(4),.NICS(2)) trunks(.endpoints(endpoints),.leaves(down));
    for(p=0;p<2;p=p+1) begin:planes
        rt_procurement_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*128+:128]));
        rt_small_dc_rotated_uplinks #(.LEAVES(4),.SPINES(2),.UPLINKS(4),
            .SPINE_PORTS(64),.LENGTH_MM(15000)) uplinks(.leaves(up[p*16+:16]),.spines(spines[p*128+:128]));
    end
endmodule
// Composition bound to spec `configured.eval.datacenter.v1` instantiating
// rt_procurement_hall. Ports: none.
(* rt_spec="configured.eval.datacenter.v1" *)
module rt_procurement_datacenter; rt_procurement_hall HALL(); endmodule
