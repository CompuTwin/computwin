// Source-configured 25G LC equipment. Each project supplies its exact pin inventory.
(* blackbox, rt_spec="configured.small_dc.computer.v1" *)
module rt_small_dc_computer(inout wire p); endmodule
// Black-box leaf cell bound to spec `configured.small_dc.leaf.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=0.
(* blackbox, rt_spec="configured.small_dc.leaf.v1" *)
module rt_small_dc_leaf #(parameter PORTS=0)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.small_dc.spine.v1`. Ports:
// inout [PORTS-1:0] p. Parameters: PORTS=0.
(* blackbox, rt_spec="configured.small_dc.spine.v1" *)
module rt_small_dc_spine #(parameter PORTS=0)(inout wire [PORTS-1:0] p); endmodule
// Black-box leaf cell bound to spec `configured.small_dc.compute_panel.v1`. Ports:
// inout [3:0] front; inout back.
(* blackbox, rt_spec="configured.small_dc.compute_panel.v1" *)
module rt_small_dc_compute_panel(inout wire [3:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.small_dc.leaf_panel.v1`. Ports:
// inout [POSITIONS-1:0] front; inout back. Parameters: POSITIONS=0.
(* blackbox, rt_spec="configured.small_dc.leaf_panel.v1" *)
module rt_small_dc_leaf_panel #(parameter POSITIONS=0)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell bound to spec `configured.small_dc.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.small_dc.fiber.v1" *)
module rt_small_dc_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.small_dc.compute_rack.v1` instantiating
// rt_small_dc_compute_panel, rt_small_dc_computer, rt_small_dc_decimal_permutation,
// rt_small_dc_fiber. Ports: inout [3:0] p. Parameters: ORDINAL_BASE=0.
(* rt_spec="configured.small_dc.compute_rack.v1" *)
module rt_small_dc_compute_rack #(parameter ORDINAL_BASE=0)(inout wire [3:0] p);
    wire [3:0] front,ordered_front,nic;
    rt_small_dc_decimal_permutation #(.FIRST(ORDINAL_BASE),.STEP(1),.COUNT(4)) order(.logical_ports(ordered_front),.physical_ports(front));
    rt_small_dc_compute_panel panel(.front(front),.back(p));
    genvar c;
    for(c=0;c<4;c=c+1) begin:nodes
        rt_small_dc_computer node(.p(nic[c]));
        rt_small_dc_fiber #(.LENGTH_MM(1000)) patch(.a(nic[c]),.b(ordered_front[c]));
    end
endmodule
// Composition bound to spec `configured.small_dc.leaf_rack.v1` instantiating
// rt_small_dc_decimal_permutation, rt_small_dc_fiber, rt_small_dc_leaf,
// rt_small_dc_leaf_panel. Ports: inout [ACTIVE_DOWN-1:0] down; inout up. Parameters:
// PORTS=0, ACTIVE_DOWN=0, LEAF_INDEX=0.
(* rt_spec="configured.small_dc.leaf_rack.v1" *)
module rt_small_dc_leaf_rack #(parameter PORTS=0, ACTIVE_DOWN=0, LEAF_INDEX=0)(
    inout wire [ACTIVE_DOWN-1:0] down,up
);
    wire [ACTIVE_DOWN-1:0] front,ordered_front;
    rt_small_dc_decimal_permutation #(.FIRST(LEAF_INDEX),.STEP(2),.COUNT(ACTIVE_DOWN)) order(.logical_ports(ordered_front),.physical_ports(front));
    wire [PORTS-1:0] p;
    rt_small_dc_leaf_panel #(.POSITIONS(ACTIVE_DOWN)) panel(.front(front),.back(down));
    rt_small_dc_leaf #(.PORTS(PORTS)) leaf(.p(p));
    assign up=p[PORTS/2+:ACTIVE_DOWN];
    genvar k;
    for(k=0;k<ACTIVE_DOWN;k=k+1) begin:patches
        rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(ordered_front[k]),.b(p[k]));
    end
endmodule
// Composition bound to spec `configured.small_dc.spine_rack.v1` instantiating
// rt_small_dc_spine. Ports: inout [PORTS-1:0] p. Parameters: PORTS=0.
(* rt_spec="configured.small_dc.spine_rack.v1" *)
module rt_small_dc_spine_rack #(parameter PORTS=0)(inout wire [PORTS-1:0] p);
    rt_small_dc_spine #(.PORTS(PORTS)) spine(.p(p));
endmodule
// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_compute_rack, rt_small_dc_endpoint_trunks, rt_small_dc_leaf_rack. Ports:
// inout [4*RACKS-1:0] up. Parameters: RACKS=0, LEAF_PORTS=0, TRUNK_MM=0.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_small_dc_row #(parameter RACKS=0,LEAF_PORTS=0,TRUNK_MM=0)(
    inout wire [4*RACKS-1:0] up
);
    wire [4*RACKS-1:0] endpoints,down;
    genvar r,l;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_small_dc_compute_rack #(.ORDINAL_BASE(r*4)) rack(.p(endpoints[r*4+:4]));
    end
    for(l=0;l<2;l=l+1) begin:leaves
        rt_small_dc_leaf_rack #(.PORTS(LEAF_PORTS),.ACTIVE_DOWN(2*RACKS),.LEAF_INDEX(l)) rack(
            .down(down[l*2*RACKS+:2*RACKS]),.up(up[l*2*RACKS+:2*RACKS]));
    end
    rt_small_dc_endpoint_trunks #(.RACKS(RACKS),.LENGTH_MM(TRUNK_MM)) trunks(
        .endpoints(endpoints),.leaves(down));
endmodule
// Composition bound to spec `configured.small_dc.row.v1` instantiating
// rt_small_dc_spine_rack. Ports: inout [2*PORTS-1:0] p. Parameters: PORTS=0.
(* rt_spec="configured.small_dc.row.v1" *)
module rt_small_dc_spine_row #(parameter PORTS=0)(inout wire [2*PORTS-1:0] p);
    genvar s;
    for(s=0;s<2;s=s+1) begin:spines
        rt_small_dc_spine_rack #(.PORTS(PORTS)) rack(.p(p[s*PORTS+:PORTS]));
    end
endmodule
// Composition bound to spec `configured.small_dc.hall.v1` instantiating
// rt_small_dc_rotated_uplinks, rt_small_dc_row, rt_small_dc_spine_row. Ports: none.
// Parameters: ROWS=2, RACKS=0, LEAF_PORTS=0, SPINE_PORTS=0, TRUNK_MM=0, UPLINK_MM=0.
// Invalid parameters elaborate rt_error_small_dc_dimensions_or_capacity.
(* rt_spec="configured.small_dc.hall.v1" *)
module rt_small_dc_hall #(
    parameter ROWS=2,RACKS=0,LEAF_PORTS=0,SPINE_PORTS=0,TRUNK_MM=0,UPLINK_MM=0
);
    if(ROWS<1 || ROWS>2 || RACKS<=0 || 4*RACKS>LEAF_PORTS ||
       ROWS*2*RACKS>SPINE_PORTS || TRUNK_MM<=0 || UPLINK_MM<=0) begin:invalid
        rt_error_small_dc_dimensions_or_capacity fail();
    end
    wire [ROWS*4*RACKS-1:0] up;
    wire [2*SPINE_PORTS-1:0] spines;
    genvar r;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_small_dc_row #(.RACKS(RACKS),.LEAF_PORTS(LEAF_PORTS),.TRUNK_MM(TRUNK_MM)) row(
            .up(up[r*4*RACKS+:4*RACKS]));
    end
    rt_small_dc_spine_row #(.PORTS(SPINE_PORTS)) spine_row(.p(spines));
    rt_small_dc_rotated_uplinks #(.LEAVES(ROWS*2),.SPINES(2),.UPLINKS(2*RACKS),
        .SPINE_PORTS(SPINE_PORTS),.LENGTH_MM(UPLINK_MM)) uplinks(.leaves(up),.spines(spines));
endmodule
// Composition bound to spec `configured.small_dc.datacenter.v1` instantiating
// rt_small_dc_hall. Ports: none. Parameters: ROWS=2, RACKS=0, LEAF_PORTS=0,
// SPINE_PORTS=0, TRUNK_MM=0, UPLINK_MM=0.
(* rt_spec="configured.small_dc.datacenter.v1" *)
module rt_small_dc_datacenter #(
    parameter ROWS=2,RACKS=0,LEAF_PORTS=0,SPINE_PORTS=0,TRUNK_MM=0,UPLINK_MM=0
);
    rt_small_dc_hall #(.ROWS(ROWS),.RACKS(RACKS),.LEAF_PORTS(LEAF_PORTS),
        .SPINE_PORTS(SPINE_PORTS),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule
