// Two independent NIC planes, explicit switch cage/face inventory and cable instances.
(* rt_spec="lane.breakout.datacenter.v1" *)
module rt_breakout_datacenter #(parameter RACKS=4);
    rt_breakout_hall #(.RACKS(RACKS)) HALL();
endmodule
// Composition bound to spec `lane.breakout.plane.v1` instantiating
// rt_breakout_leaf_rack. Ports: inout [RACKS*16-1:0] down; inout up. Parameters:
// PLANE_ORDINAL=-1, RACKS=4.
(* rt_spec="lane.breakout.plane.v1" *)
module rt_breakout_leaf_plane #(parameter PLANE_ORDINAL=-1,RACKS=4)(inout wire [RACKS*16-1:0] down,up);
    genvar l;
    for(l=0;l<1;l=l+1) begin:leaves
        rt_breakout_leaf_rack #(.RACKS(RACKS)) rack(.down(down),.up(up));
    end
endmodule
// Composition bound to spec `lane.breakout.row.v1` instantiating
// rt_breakout_compute_rack, rt_breakout_fiber, rt_breakout_leaf_plane,
// rt_small_dc_decimal_permutation. Ports: inout [RACKS*32-1:0] up. Parameters: RACKS=4.
(* rt_spec="lane.breakout.row.v1" *)
module rt_breakout_row #(parameter RACKS=4)(inout wire [RACKS*32-1:0] up);
    wire [RACKS*32-1:0] compute_back;
    wire [RACKS*32-1:0] leaf_back,leaf_ordered;
    genvar r,p,c;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_breakout_compute_rack #(.ORDINAL(r)) rack(.p(compute_back[r*32+:32]));
    end
    for(p=0;p<2;p=p+1) begin:planes
        rt_breakout_leaf_plane #(.PLANE_ORDINAL(p),.RACKS(RACKS)) plane(.down(leaf_back[p*RACKS*16+:RACKS*16]),.up(up[p*RACKS*16+:RACKS*16]));
        rt_small_dc_decimal_permutation #(.COUNT(RACKS*16),.FIRST(0),.STEP(1)) destination_order(
            .logical_ports(leaf_ordered[p*RACKS*16+:RACKS*16]),.physical_ports(leaf_back[p*RACKS*16+:RACKS*16]));
    end
    for(r=0;r<RACKS;r=r+1) begin:trunk_racks
        for(p=0;p<2;p=p+1) begin:planes
            wire [15:0] compute_ordered;
            rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(r*16),.STEP(1)) source_order(
                .logical_ports(compute_ordered),.physical_ports(compute_back[r*32+p*16+:16]));
            for(c=0;c<16;c=c+1) begin:trunks
                rt_breakout_fiber #(.LENGTH_MM(4000)) cable(.a(compute_ordered[c]),.b(leaf_ordered[p*RACKS*16+r*16+c]));
            end
        end
    end
endmodule
// Composition bound to spec `lane.breakout.row.v1` instantiating
// rt_breakout_spine_rack. Ports: inout [127:0] p.
(* rt_spec="lane.breakout.row.v1" *)
module rt_breakout_spine_row(inout wire [127:0] p);
    genvar s;
    for(s=0;s<1;s=s+1) begin:racks
        rt_breakout_spine_rack rack(.p(p));
    end
endmodule
// Composition bound to spec `lane.breakout.plane.v1` instantiating rt_breakout_fiber,
// rt_breakout_spine_row. Ports: inout [RACKS*16-1:0] down. Parameters:
// PLANE_ORDINAL=-1, RACKS=4.
(* rt_spec="lane.breakout.plane.v1" *)
module rt_breakout_spine_plane #(parameter PLANE_ORDINAL=-1,RACKS=4)(inout wire [RACKS*16-1:0] down);
    wire [127:0] ports;
    rt_breakout_spine_row spine_row(.p(ports));
    genvar k;
    for(k=0;k<RACKS*16;k=k+1) begin:uplinks
        rt_breakout_fiber #(.LENGTH_MM(12000)) cable(.a(down[k]),.b(ports[k]));
    end
endmodule
// Composition bound to spec `lane.breakout.hall.v1` instantiating rt_breakout_row,
// rt_breakout_spine_plane. Ports: none. Parameters: RACKS=4. Invalid parameters
// elaborate rt_error_breakout_racks_must_fit_original_row.
(* rt_spec="lane.breakout.hall.v1" *)
module rt_breakout_hall #(parameter RACKS=4);
    if(RACKS<1 || RACKS>4) begin:invalid
        rt_error_breakout_racks_must_fit_original_row fail();
    end
    wire [RACKS*32-1:0] up;
    genvar r,p;
    for(r=0;r<1;r=r+1) begin:rows
        rt_breakout_row #(.RACKS(RACKS)) row(.up(up));
    end
    for(p=0;p<2;p=p+1) begin:planes
        rt_breakout_spine_plane #(.PLANE_ORDINAL(p),.RACKS(RACKS)) plane(.down(up[p*RACKS*16+:RACKS*16]));
    end
endmodule
