// OCP OPG256 dual-plane composition: RACKS four-computer racks (1..8), eight
// backend rail leaves split across two planes of two spines, and a two-leaf,
// one-spine frontend. Every cable is an authored 30 m source length.

// Server s=r*4+c backend NIC k reaches rail leaf k%8 at port 2*s+k/8. Frontend
// NIC 16+l reaches frontend leaf l at port 5*r+c; leaf uplink k is port 5*k+4.
(* rt_spec="configured.opg256_full.scope.row.v1" *)
module rt_opg_full_row #(parameter RACKS=8)(inout wire [255:0] up, inout wire [63:0] fe_up);
    wire [RACKS*64-1:0] be;
    wire [RACKS*8-1:0] fe;
    wire [511:0] down;
    wire [319:0] fe_p;
    genvar r,c,k,l;
    generate
        for(r=0;r<RACKS;r=r+1) begin:racks
            rt_opg_full_compute_rack rack(.be(be[r*64+:64]),.fe(fe[r*8+:8]));
        end
        for(l=0;l<8;l=l+1) begin:leaves
            rt_opg_full_leaf_rack rack(.down(down[l*64+:64]),.up(up[l*32+:32]));
        end
        for(l=0;l<2;l=l+1) begin:fe_leaves
            rt_opg_full_fe_leaf_rack rack(.p(fe_p[l*160+:160]));
            for(k=0;k<32;k=k+1) begin:uplinks
                assign fe_up[l*32+k]=fe_p[l*160+5*k+4];
            end
        end
        for(r=0;r<RACKS;r=r+1) begin:servers
            for(c=0;c<4;c=c+1) begin:computers
                for(k=0;k<16;k=k+1) begin:backend
                    rt_opg_full_fiber12 #(.LENGTH_MM(30000)) cable(
                        .a(be[r*64+c*16+k]),.b(down[(k%8)*64+2*(r*4+c)+k/8]));
                end
                for(l=0;l<2;l=l+1) begin:frontend
                    rt_opg_full_fiber8 #(.LENGTH_MM(30000)) cable(
                        .a(fe[r*8+c*2+l]),.b(fe_p[l*160+5*r+c]));
                end
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.opg256_full.scope.row.v1` instantiating
// rt_opg_full_spine_rack. Ports: inout [127:0] p.
(* rt_spec="configured.opg256_full.scope.row.v1" *)
module rt_opg_full_spine_row(inout wire [127:0] p);
    genvar s;
    generate for(s=0;s<2;s=s+1) begin:racks
        rt_opg_full_spine_rack rack(.p(p[s*64+:64]));
    end endgenerate
endmodule
// Composition bound to spec `configured.opg256_full.scope.plane.v1` instantiating
// rt_opg_full_spine_row. Ports: inout [127:0] p.
(* rt_spec="configured.opg256_full.scope.plane.v1" *)
module rt_opg_full_plane(inout wire [127:0] p);
    rt_opg_full_spine_row spine_row(.p(p));
endmodule
// Composition bound to spec `configured.opg256_full.scope.row.v1` instantiating
// rt_opg_full_spine_rack. Ports: inout [63:0] p.
(* rt_spec="configured.opg256_full.scope.row.v1" *)
module rt_opg_full_fe_spine_row(inout wire [63:0] p);
    rt_opg_full_spine_rack rack(.p(p));
endmodule
// Contiguous uplinks: leaf L uplink j reaches plane L%2, spine j/16, port (L/2)*16+j%16.
// Frontend leaf l uplink k reaches frontend spine port 32*l+k.
(* rt_spec="configured.opg256_full.scope.hall.v1" *)
module rt_opg_full_hall #(parameter RACKS=8);
    if(RACKS<1 || RACKS>8) begin:invalid_population
        rt_error_opg256_racks_must_be_one_to_eight fail();
    end
    wire [255:0] up;
    wire [63:0] fe_up,fe_spine;
    wire [255:0] spines;
    genvar p,l,j;
    rt_opg_full_row #(.RACKS(RACKS)) row(.up(up),.fe_up(fe_up));
    generate
        for(p=0;p<2;p=p+1) begin:planes
            rt_opg_full_plane plane(.p(spines[p*128+:128]));
        end
        for(l=0;l<8;l=l+1) begin:leaf_uplinks
            for(j=0;j<32;j=j+1) begin:ports
                rt_opg_full_fiber16 #(.LENGTH_MM(30000)) cable(
                    .a(up[l*32+j]),.b(spines[(l%2)*128+(j/16)*64+(l/2)*16+j%16]));
            end
        end
        for(l=0;l<2;l=l+1) begin:fe_uplinks
            for(j=0;j<32;j=j+1) begin:ports
                rt_opg_full_fiber16 #(.LENGTH_MM(30000)) cable(.a(fe_up[l*32+j]),.b(fe_spine[l*32+j]));
            end
        end
    endgenerate
    rt_opg_full_fe_spine_row fe_spine_row(.p(fe_spine));
endmodule
// Composition bound to spec `configured.opg256_full.scope.datacenter.v1` instantiating
// rt_opg_full_hall. Ports: none. Parameters: RACKS=8.
(* rt_spec="configured.opg256_full.scope.datacenter.v1" *)
module rt_opg_full_datacenter #(parameter RACKS=8);
    rt_opg_full_hall #(.RACKS(RACKS)) HALL();
endmodule
