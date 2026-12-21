// Configured 400G whole-connector paths. No vendor pinout or physical geometry is inferred.
(* blackbox, rt_spec="configured.onboarding.panels.panel16.v1" *)
module rt_onboarding_panel16(inout wire [15:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.panels.panel8.v1`. Ports:
// inout [7:0] front; inout back.
(* blackbox, rt_spec="configured.onboarding.panels.panel8.v1" *)
module rt_onboarding_panel8(inout wire [7:0] front,back); endmodule

// Composition bound to spec `configured.onboarding.panels.compute_rack.v1`
// instantiating rt_onboarding_four_computer, rt_onboarding_four_fiber,
// rt_onboarding_panel16. Ports: inout [15:0] p.
(* rt_spec="configured.onboarding.panels.compute_rack.v1" *)
module rt_onboarding_panels_compute_rack(inout wire [15:0] p);
    wire [15:0] nodes_p,front;
    rt_onboarding_panel16 panel(.front(front),.back(p));
    genvar n,k;
    generate for(n=0;n<4;n=n+1) begin:nodes
        rt_onboarding_four_computer node(.p(nodes_p[n*4+:4]));
        for(k=0;k<4;k=k+1) begin:patches
            rt_onboarding_four_fiber #(.LENGTH_MM(1000)) cable(.a(nodes_p[n*4+k]),.b(front[k*4+n]));
        end
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.panels.leaf_rack.v1` instantiating
// rt_onboarding_four_fiber, rt_onboarding_four_leaf, rt_onboarding_panel8. Ports:
// inout [7:0] down; inout up.
(* rt_spec="configured.onboarding.panels.leaf_rack.v1" *)
module rt_onboarding_panels_leaf_rack(inout wire [7:0] down,up);
    wire [7:0] front;
    wire [31:0] leaf_p;
    rt_onboarding_panel8 panel(.front(front),.back(down));
    rt_onboarding_four_leaf leaf(.p(leaf_p));
    assign up=leaf_p[16+:8];
    genvar k;
    generate for(k=0;k<8;k=k+1) begin:patches
        rt_onboarding_four_fiber #(.LENGTH_MM(1000)) cable(.a(front[k]),.b(leaf_p[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.panels.plane.v1` instantiating
// rt_onboarding_panels_leaf_rack. Ports: inout [7:0] down; inout up. Parameters:
// PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.panels.plane.v1" *)
module rt_onboarding_panels_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [7:0] down,up);
    rt_onboarding_panels_leaf_rack rack(.down(down),.up(up));
endmodule
// Composition bound to spec `configured.onboarding.panels.row.v1` instantiating
// rt_onboarding_four_fiber, rt_onboarding_panels_compute_rack,
// rt_onboarding_panels_leaf_plane. Ports: inout [31:0] up.
(* rt_spec="configured.onboarding.panels.row.v1" *)
module rt_onboarding_panels_row(inout wire [31:0] up);
    wire [31:0] endpoints,leaves;
    genvar r,p,c;
    generate
        for(r=0;r<2;r=r+1) begin:racks
            rt_onboarding_panels_compute_rack rack(.p(endpoints[r*16+:16]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_panels_leaf_plane #(.PLANE_ORDINAL(p)) plane(.down(leaves[p*8+:8]),.up(up[p*8+:8]));
            for(c=0;c<8;c=c+1) begin:computers
                rt_onboarding_four_fiber #(.LENGTH_MM(14000)) cable(.a(endpoints[(c/4)*16+p*4+c%4]),.b(leaves[p*8+c]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.panels.datacenter.v1` instantiating
// rt_onboarding_panels_hall. Ports: none. Parameters: ROWS=2.
(* rt_spec="configured.onboarding.panels.datacenter.v1" *)
module rt_onboarding_panels_datacenter #(parameter ROWS=2);
    rt_onboarding_panels_hall #(.ROWS(ROWS)) HALL();
endmodule
// Composition bound to spec `configured.onboarding.panels.hall.v1` instantiating
// rt_onboarding_four_fiber, rt_onboarding_four_spine_plane, rt_onboarding_panels_row.
// Ports: none. Parameters: ROWS=2. Invalid parameters elaborate
// rt_error_onboarding_rows_must_be_one_or_two.
(* rt_spec="configured.onboarding.panels.hall.v1" *)
module rt_onboarding_panels_hall #(parameter ROWS=2);
    if(ROWS<1 || ROWS>2) begin:invalid_population
        rt_error_onboarding_rows_must_be_one_or_two fail();
    end
    wire [ROWS*32-1:0] up;
    wire [127:0] spines;
    genvar r,p,k;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_onboarding_panels_row row(.up(up[r*32+:32]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_four_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*32+:32]));
            for(r=0;r<ROWS;r=r+1) begin:rows
                for(k=0;k<8;k=k+1) begin:ports
                    rt_onboarding_four_fiber #(.LENGTH_MM(18000)) cable(.a(up[(r*4+p)*8+k]),.b(spines[p*32+r*8+k]));
                end
            end
        end
    endgenerate
endmodule
