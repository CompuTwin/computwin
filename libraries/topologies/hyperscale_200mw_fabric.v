// Named-200MW hyperscale hall: compute rows with in-row per-plane leaf racks and
// one spine row per plane. Every count and length is an explicit design
// parameter from the original; the ordinal, panel and striping formulas are the
// authored wiring, not engine inference. NICS equals the plane count: NIC n of
// every tray serves plane n. Row-plane ordinal o=k*8+t (rack k, tray t) reaches
// leaf rack o%LEAF_RACKS at leaf port o/LEAF_RACKS through compute and leaf
// patch panels (1 m patches, TRUNK_MM trunk). Leaf g=row*LEAF_RACKS+L of a plane
// stripes UPLINKS links over the plane's SPINES (round robin, UPLINK_MM).
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.datacenter.v1" : "hyperscale_200mw_planar.scope.datacenter.v1" *)
module rt_hs200_datacenter #(parameter PRODUCT=0,NICS=2,ROWS=8,RACKS=22,LEAF_RACKS=6,
    UPLINKS=30,SPINES=48,TRUNK_MM=3000,UPLINK_MM=50000);
    rt_hs200_hall #(.PRODUCT(PRODUCT),.NICS(NICS),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),
        .UPLINKS(UPLINKS),.SPINES(SPINES),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule

// Composition instantiating rt_hs200_leaf_rack. Ports: inout [LEAF_RACKS*30-1:0] down;
// inout [LEAF_RACKS*UPLINKS-1:0] up. Parameters: PLANE_ORDINAL=-1, PRODUCT=0,
// LEAF_RACKS=6, ORDINALS=176, UPLINKS=30.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.plane.v1" : "hyperscale_200mw_planar.scope.plane.v1" *)
module rt_hs200_leaf_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0,LEAF_RACKS=6,ORDINALS=176,UPLINKS=30)(
    inout wire [LEAF_RACKS*30-1:0] down,inout wire [LEAF_RACKS*UPLINKS-1:0] up);
    genvar l;
    for(l=0;l<LEAF_RACKS;l=l+1) begin:leaf_racks
        rt_hs200_leaf_rack #(.PRODUCT(PRODUCT),.L(l),.LEAF_RACKS(LEAF_RACKS),.ORDINALS(ORDINALS),.UPLINKS(UPLINKS)) unit(
            .down(down[l*30+:30]),.up(up[l*UPLINKS+:UPLINKS]));
    end
endmodule

// Composition instantiating rt_hs200_compute_rack, rt_hs200_fiber, rt_hs200_leaf_plane.
// Ports: inout [NICS*LEAF_RACKS*UPLINKS-1:0] up. Parameters: PRODUCT=0, NICS=2,
// RACKS=22, LEAF_RACKS=6, UPLINKS=30, TRUNK_MM=3000. Invalid parameters elaborate
// rt_error_hyperscale_200mw_panel_order_is_not_a_rotation.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.row.v1" : "hyperscale_200mw_planar.scope.row.v1" *)
module rt_hs200_row #(parameter PRODUCT=0,NICS=2,RACKS=22,LEAF_RACKS=6,UPLINKS=30,TRUNK_MM=3000)(
    inout wire [NICS*LEAF_RACKS*UPLINKS-1:0] up);
    localparam ORDINALS=RACKS*8;
    function integer rt_hs200_decimal_less;
        input integer a,b;
        integer pa,pb,da,db,i,done;
        begin
            pa=1; for(i=0;i<9 && pa*10<=a;i=i+1) pa=pa*10;
            pb=1; for(i=0;i<9 && pb*10<=b;i=i+1) pb=pb*10;
            rt_hs200_decimal_less=0; done=0;
            for(i=0;i<10 && !done;i=i+1) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da<db) begin rt_hs200_decimal_less=1; done=1; end
                else if(da>db) done=1;
                else if(pa==1) begin rt_hs200_decimal_less=(pb!=1); done=1; end
                else if(pb==1) done=1;
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    // Decimal-string rank of o among {x < ordinals : x%step==l}.
    function integer rt_hs200_decimal_rank;
        input integer o,l,step,ordinals;
        integer x;
        begin
            rt_hs200_decimal_rank=0;
            for(x=l;x<ordinals;x=x+step)
                if(rt_hs200_decimal_less(x,o)) rt_hs200_decimal_rank=rt_hs200_decimal_rank+1;
        end
    endfunction
    // Decimal rank of rack k's first ordinal among its own eight ordinals.
    function integer rt_hs200_rotation;
        input integer k;
        integer x;
        begin
            rt_hs200_rotation=0;
            for(x=k*8;x<k*8+8;x=x+1)
                if(rt_hs200_decimal_less(x,k*8)) rt_hs200_rotation=rt_hs200_rotation+1;
        end
    endfunction
    wire [RACKS*NICS*8-1:0] compute_back;
    wire [NICS*LEAF_RACKS*30-1:0] leaf_back;
    genvar k,p,t;
    for(k=0;k<RACKS;k=k+1) begin:racks
        rt_hs200_compute_rack #(.PRODUCT(PRODUCT),.NICS(NICS),.ROT(rt_hs200_rotation(k))) unit(
            .fabric(compute_back[k*NICS*8+:NICS*8]));
        // The rack's patch rotation must be exactly the original's decimal ordering.
        for(t=0;t<8;t=t+1) begin:order
            if((t+rt_hs200_rotation(k))%8!=rt_hs200_decimal_rank(k*8+t,k*8,1,k*8+8)) begin:not_rotation
                rt_error_hyperscale_200mw_panel_order_is_not_a_rotation fail();
            end
        end
    end
    for(p=0;p<NICS;p=p+1) begin:leaf_planes
        rt_hs200_leaf_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT),.LEAF_RACKS(LEAF_RACKS),.ORDINALS(ORDINALS),.UPLINKS(UPLINKS)) plane(
            .down(leaf_back[p*LEAF_RACKS*30+:LEAF_RACKS*30]),.up(up[p*LEAF_RACKS*UPLINKS+:LEAF_RACKS*UPLINKS]));
    end
    for(p=0;p<NICS;p=p+1) begin:trunks
        for(k=0;k<RACKS;k=k+1) begin:racks
            for(t=0;t<8;t=t+1) begin:computers
                rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(TRUNK_MM)) cable(
                    .a(compute_back[k*NICS*8+p*8+(t+rt_hs200_rotation(k))%8]),
                    .b(leaf_back[(p*LEAF_RACKS+(k*8+t)%LEAF_RACKS)*30
                        +rt_hs200_decimal_rank(k*8+t,(k*8+t)%LEAF_RACKS,LEAF_RACKS,ORDINALS)]));
            end
        end
    end
endmodule

// Composition instantiating rt_hs200_spine_rack. Ports: inout [SPINES*32-1:0] p.
// Parameters: PRODUCT=0, SPINES=48.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.row.v1" : "hyperscale_200mw_planar.scope.row.v1" *)
module rt_hs200_spine_row #(parameter PRODUCT=0,SPINES=48)(inout wire [SPINES*32-1:0] p);
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:racks rt_hs200_spine_rack #(.PRODUCT(PRODUCT)) unit(.p(p[s*32+:32])); end
endmodule
// Composition instantiating rt_hs200_spine_row. Ports: inout [SPINES*32-1:0] p.
// Parameters: PLANE_ORDINAL=-1, PRODUCT=0, SPINES=48.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.plane.v1" : "hyperscale_200mw_planar.scope.plane.v1" *)
module rt_hs200_spine_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0,SPINES=48)(inout wire [SPINES*32-1:0] p);
    rt_hs200_spine_row #(.PRODUCT(PRODUCT),.SPINES(SPINES)) spine_row(.p(p));
endmodule

// Composition instantiating rt_hs200_fiber, rt_hs200_row, rt_hs200_spine_plane,
// rt_rotating_tier_ports. Ports: none. Parameters: PRODUCT=0, NICS=2, ROWS=8, RACKS=22,
// LEAF_RACKS=6, UPLINKS=30, SPINES=48, TRUNK_MM=3000, UPLINK_MM=50000. Invalid
// parameters elaborate rt_error_hyperscale_200mw_dimensions_exceed_authored_envelope.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.scope.hall.v1" : "hyperscale_200mw_planar.scope.hall.v1" *)
module rt_hs200_hall #(parameter PRODUCT=0,NICS=2,ROWS=8,RACKS=22,LEAF_RACKS=6,UPLINKS=30,SPINES=48,
    TRUNK_MM=3000,UPLINK_MM=50000);
    // The authored envelope: every leaf rack's ordinals fit its 30-position panel
    // and 32 downlink ports; uplinks fit ports 32..63. Spine port capacity is
    // enforced by the striping module.
    if(NICS!=(PRODUCT==0 ? 2 : 4) || ROWS<1 || RACKS<1 || LEAF_RACKS<1 || UPLINKS<1 || UPLINKS>32 || SPINES<1
            || (RACKS*8+LEAF_RACKS-1)/LEAF_RACKS>30) begin:invalid_dimensions
        rt_error_hyperscale_200mw_dimensions_exceed_authored_envelope fail();
    end
    wire [ROWS*NICS*LEAF_RACKS*UPLINKS-1:0] up;
    genvar r,p,g,u;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_hs200_row #(.PRODUCT(PRODUCT),.NICS(NICS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),.UPLINKS(UPLINKS),
            .TRUNK_MM(TRUNK_MM)) row(.up(up[r*NICS*LEAF_RACKS*UPLINKS+:NICS*LEAF_RACKS*UPLINKS]));
    end
    for(p=0;p<NICS;p=p+1) begin:planes
        wire [SPINES*32-1:0] spine_ports;
        wire [ROWS*LEAF_RACKS*UPLINKS-1:0] targets;
        rt_hs200_spine_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT),.SPINES(SPINES)) plane(.p(spine_ports));
        rt_rotating_tier_ports #(.SOURCES(ROWS*LEAF_RACKS),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(UPLINKS),
            .PORTS_PER_DESTINATION(32)) distribution(.source_side(targets),.destination_side(spine_ports));
        for(g=0;g<ROWS*LEAF_RACKS;g=g+1) begin:leaves
            for(u=0;u<UPLINKS;u=u+1) begin:uplinks
                rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(UPLINK_MM)) cable(
                    .a(up[(g/LEAF_RACKS)*NICS*LEAF_RACKS*UPLINKS+(p*LEAF_RACKS+g%LEAF_RACKS)*UPLINKS+u]),
                    .b(targets[g*UPLINKS+u]));
            end
        end
    end
endmodule
