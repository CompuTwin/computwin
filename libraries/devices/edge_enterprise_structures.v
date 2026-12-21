// Structural-source composition keeps panel inventory and uplink population
// independent from populated downlinks. Device/cable primitives are shared.
(* rt_spec="configured.small_dc.leaf_rack.v1" *)
module rt_structural_small_dc_leaf_rack #(
    parameter PORTS=0,ACTIVE_DOWN=0,UPLINKS=0,PANEL_POSITIONS=0,LEAF_INDEX=0
)(inout wire [ACTIVE_DOWN-1:0] down, inout wire [UPLINKS-1:0] up);
    wire [PANEL_POSITIONS-1:0] front,back;
    wire [ACTIVE_DOWN-1:0] ordered_front;
    wire [PORTS-1:0] p;
    assign down=back[ACTIVE_DOWN-1:0];
    assign up=p[PORTS/2+:UPLINKS];
    rt_small_dc_decimal_permutation #(.FIRST(LEAF_INDEX),.STEP(2),.COUNT(ACTIVE_DOWN)) order(
        .logical_ports(ordered_front),.physical_ports(front[ACTIVE_DOWN-1:0]));
    rt_small_dc_leaf_panel #(.POSITIONS(PANEL_POSITIONS)) panel(.front(front),.back(back));
    rt_small_dc_leaf #(.PORTS(PORTS)) leaf(.p(p));
    genvar k;
    for(k=0;k<ACTIVE_DOWN;k=k+1) begin:patches
        rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(ordered_front[k]),.b(p[k]));
    end
endmodule
// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_compute_rack, rt_small_dc_endpoint_trunks,
// rt_structural_small_dc_leaf_rack. Ports: inout [2*UPLINKS-1:0] up. Parameters:
// RACKS=0, LEAF_PORTS=0, UPLINKS=0, PANEL_POSITIONS=0, TRUNK_MM=0.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_structural_small_dc_row #(
    parameter RACKS=0,LEAF_PORTS=0,UPLINKS=0,PANEL_POSITIONS=0,TRUNK_MM=0
)(inout wire [2*UPLINKS-1:0] up);
    wire [4*RACKS-1:0] endpoints,down;
    genvar r,l;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_small_dc_compute_rack #(.ORDINAL_BASE(r*4)) rack(.p(endpoints[r*4+:4]));
    end
    for(l=0;l<2;l=l+1) begin:leaves
        rt_structural_small_dc_leaf_rack #(.PORTS(LEAF_PORTS),.ACTIVE_DOWN(2*RACKS),
            .UPLINKS(UPLINKS),.PANEL_POSITIONS(PANEL_POSITIONS),.LEAF_INDEX(l)) rack(
            .down(down[l*2*RACKS+:2*RACKS]),.up(up[l*UPLINKS+:UPLINKS]));
    end
    rt_small_dc_endpoint_trunks #(.RACKS(RACKS),.LENGTH_MM(TRUNK_MM)) trunks(
        .endpoints(endpoints),.leaves(down));
endmodule
// Composition bound to spec `configured.small_dc.hall.v1` instantiating
// rt_small_dc_rotated_uplinks, rt_small_dc_spine_row, rt_structural_small_dc_row.
// Ports: none. Parameters: ROWS=2, RACKS=0, LEAF_PORTS=0, SPINE_PORTS=0, UPLINKS=0,
// PANEL_POSITIONS=0, TRUNK_MM=0, UPLINK_MM=0. Invalid parameters elaborate
// rt_error_structural_small_dc_dimensions_or_capacity.
(* rt_spec="configured.small_dc.hall.v1" *)
module rt_structural_small_dc_hall #(
    parameter ROWS=2,RACKS=0,LEAF_PORTS=0,SPINE_PORTS=0,UPLINKS=0,
    PANEL_POSITIONS=0,TRUNK_MM=0,UPLINK_MM=0
);
    if(ROWS<1 || ROWS>2 || RACKS<=0 || 4*RACKS>LEAF_PORTS ||
       UPLINKS<=0 || UPLINKS>LEAF_PORTS/2 || ROWS*UPLINKS>SPINE_PORTS ||
       PANEL_POSITIONS<2*RACKS || TRUNK_MM<=0 || UPLINK_MM<=0) begin:invalid
        rt_error_structural_small_dc_dimensions_or_capacity fail();
    end
    wire [ROWS*2*UPLINKS-1:0] up;
    wire [2*SPINE_PORTS-1:0] spines;
    genvar r;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_structural_small_dc_row #(.RACKS(RACKS),.LEAF_PORTS(LEAF_PORTS),
            .UPLINKS(UPLINKS),.PANEL_POSITIONS(PANEL_POSITIONS),.TRUNK_MM(TRUNK_MM)) row(
            .up(up[r*2*UPLINKS+:2*UPLINKS]));
    end
    rt_small_dc_spine_row #(.PORTS(SPINE_PORTS)) spine_row(.p(spines));
    rt_small_dc_rotated_uplinks #(.LEAVES(ROWS*2),.SPINES(2),.UPLINKS(UPLINKS),
        .SPINE_PORTS(SPINE_PORTS),.LENGTH_MM(UPLINK_MM)) uplinks(.leaves(up),.spines(spines));
endmodule
// Composition bound to spec `configured.small_dc.datacenter.v1` instantiating
// rt_structural_small_dc_hall. Ports: none. Parameters: ROWS=2, RACKS=0, LEAF_PORTS=0,
// SPINE_PORTS=0, UPLINKS=0, PANEL_POSITIONS=0, TRUNK_MM=0, UPLINK_MM=0.
(* rt_spec="configured.small_dc.datacenter.v1" *)
module rt_structural_small_dc_datacenter #(
    parameter ROWS=2,RACKS=0,LEAF_PORTS=0,SPINE_PORTS=0,UPLINKS=0,
    PANEL_POSITIONS=0,TRUNK_MM=0,UPLINK_MM=0
);
    rt_structural_small_dc_hall #(.ROWS(ROWS),.RACKS(RACKS),.LEAF_PORTS(LEAF_PORTS),
        .SPINE_PORTS(SPINE_PORTS),.UPLINKS(UPLINKS),.PANEL_POSITIONS(PANEL_POSITIONS),
        .TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule
