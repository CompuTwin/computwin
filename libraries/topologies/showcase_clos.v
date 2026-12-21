// Showcase CLOS halls with patch-panel endpoint trunks: a two-tier hall with a
// dedicated spine row (CM-5) and a planar three-tier hall with per-row leaf
// planes and per-plane spine and core rows (Summit), and a multi-hall planar
// datacenter whose plane-p spines and cores span every hall (Colossus). Every
// tier-to-tier stripe uses the round-robin rotating-tier mapping: the shared
// rt_rotating_tier_ports for CM-5 and its closed-form equivalent for Summit
// and Colossus.

// Pure constant permutation: logical[j] is entry FIRST+j*STEP, placed at the
// rank of its decimal text among all COUNT entries (so 10 sorts before 8).
// No runtime string parsing or engine naming inference.
module rt_decimal_order_slots #(
    parameter FIRST=0, STEP=1, COUNT=1
)(inout wire [COUNT-1:0] logical,physical);
    function integer decimal_before;
        input integer a,b;
        integer pa,pb,da,db,done;
        begin
            pa=1; pb=1; done=0; decimal_before=0;
            while(a/pa>=10) pa=pa*10;
            while(b/pb>=10) pb=pb*10;
            while(!done) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da!=db) begin decimal_before=(da<db); done=1; end
                else if(pa==1 || pb==1) begin decimal_before=(pa==1 && pb!=1); done=1; end
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    function integer rank;
        input integer j;
        integer other;
        begin
            rank=0;
            for(other=0;other<COUNT;other=other+1)
                if(decimal_before(FIRST+other*STEP,FIRST+j*STEP)) rank=rank+1;
        end
    endfunction
    genvar j;
    generate
        if(COUNT<1 || STEP<1 || FIRST<0) begin:invalid
            rt_error_decimal_order_slots_dimensions fail();
        end else begin:valid
            for(j=0;j<COUNT;j=j+1) begin:positions
                assign logical[j]=physical[rank(j)];
            end
        end
    endgenerate
endmodule

// One row: RACKS compute racks and LEAVES leaf racks. Row entry e
// (rack-major, node, then NIC) reaches leaf e%LEAVES, port e/LEAVES, through a
// patch, a rack-to-rack trunk and a drop. Leaf ports UPLINK_PORT.. are uplinks.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.row.v1" : SYSTEM==1 ? "configured.showcase.summit.row.v1" : "configured.showcase.colossus.row.v1" *)
module rt_scl_row #(
    parameter SYSTEM=0, RACKS=1, NODES=8, NICS=1, COMPUTE_PANEL=8,
    LEAVES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    PATCH_MM=0, TRUNK_MM=0, DROP_MM=0
)(inout wire [LEAVES*UPLINKS-1:0] up);
    localparam PER_RACK=NODES*NICS;
    localparam ENTRIES=RACKS*PER_RACK;
    localparam PER_LEAF=ENTRIES/LEAVES;
    wire [RACKS*COMPUTE_PANEL-1:0] compute_back;
    wire [ENTRIES-1:0] compute_entries;
    wire [LEAVES*LEAF_PANEL-1:0] leaf_back;
    wire [ENTRIES-1:0] leaf_entries;
    genvar r,l,e;
    generate
        if(ENTRIES%LEAVES!=0 || UPLINK_PORT<PER_LEAF || UPLINK_PORT+UPLINKS>PORTS) begin:invalid
            rt_error_showcase_clos_row_dimensions fail();
        end
        for(r=0;r<RACKS;r=r+1) begin:racks
            rt_scl_compute_rack #(.SYSTEM(SYSTEM),.NODES(NODES),.NICS(NICS),.PANEL(COMPUTE_PANEL),
                .FIRST(r*PER_RACK),.PATCH_MM(PATCH_MM)) rack(
                .p(compute_back[r*COMPUTE_PANEL+:COMPUTE_PANEL]));
            rt_decimal_order_slots #(.FIRST(r*PER_RACK),.STEP(1),.COUNT(PER_RACK)) order(
                .logical(compute_entries[r*PER_RACK+:PER_RACK]),
                .physical(compute_back[r*COMPUTE_PANEL+:PER_RACK]));
        end
        for(l=0;l<LEAVES;l=l+1) begin:leaf_racks
            wire [PORTS-1:0] p;
            rt_scl_leaf_rack #(.SYSTEM(SYSTEM),.PORTS(PORTS),.PANEL(LEAF_PANEL),.LEAF(l),
                .LEAVES(LEAVES),.COUNT(PER_LEAF),.DROP_MM(DROP_MM)) rack(
                .p(p),.back(leaf_back[l*LEAF_PANEL+:LEAF_PANEL]));
            rt_decimal_order_slots #(.FIRST(l),.STEP(LEAVES),.COUNT(PER_LEAF)) order(
                .logical(leaf_entries[l*PER_LEAF+:PER_LEAF]),
                .physical(leaf_back[l*LEAF_PANEL+:PER_LEAF]));
            assign up[l*UPLINKS+:UPLINKS]=p[UPLINK_PORT+:UPLINKS];
        end
        for(e=0;e<ENTRIES;e=e+1) begin:trunks
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(TRUNK_MM)) cable(
                .a(compute_entries[e]),.b(leaf_entries[(e%LEAVES)*PER_LEAF+e/LEAVES]));
        end
    endgenerate
endmodule

// Composition instantiating rt_scl_spine_rack. Ports: inout [SPINES*PORTS-1:0] p.
// Parameters: SYSTEM=0, SPINES=1, PORTS=64.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.row.v1" : SYSTEM==1 ? "configured.showcase.summit.row.v1" : "configured.showcase.colossus.row.v1" *)
module rt_scl_spine_row #(parameter SYSTEM=0, SPINES=1, PORTS=64)(inout wire [SPINES*PORTS-1:0] p);
    genvar s;
    generate
        for(s=0;s<SPINES;s=s+1) begin:racks
            rt_scl_spine_rack #(.SYSTEM(SYSTEM),.PORTS(PORTS)) rack(.p(p[s*PORTS+:PORTS]));
        end
    endgenerate
endmodule

// Composition instantiating rt_scl_core_rack. Ports: inout [CORES*PORTS-1:0] p.
// Parameters: SYSTEM=0, CORES=1, PORTS=64.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.row.v1" : SYSTEM==1 ? "configured.showcase.summit.row.v1" : "configured.showcase.colossus.row.v1" *)
module rt_scl_core_row #(parameter SYSTEM=0, CORES=1, PORTS=64)(inout wire [CORES*PORTS-1:0] p);
    genvar s;
    generate
        for(s=0;s<CORES;s=s+1) begin:racks
            rt_scl_core_rack #(.SYSTEM(SYSTEM),.PORTS(PORTS)) rack(.p(p[s*PORTS+:PORTS]));
        end
    endgenerate
endmodule

// All rows, the spine row and leaf-to-spine cables. Leaf l of row r is
// rotating-tier source r*LEAVES+l.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.hall.v1" : SYSTEM==1 ? "configured.showcase.summit.hall.v1" : "configured.showcase.colossus.hall.v1" *)
module rt_scl_hall #(
    parameter SYSTEM=0, ROWS=1, RACKS=1, NODES=8, NICS=1, COMPUTE_PANEL=8,
    LEAVES=1, SPINES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, SPINE_MM=0
);
    localparam LINKS=ROWS*LEAVES*UPLINKS;
    wire [LINKS-1:0] up, spine_side;
    wire [SPINES*PORTS-1:0] spine_ports;
    genvar r,c;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_scl_row #(.SYSTEM(SYSTEM),.RACKS(RACKS),.NODES(NODES),.NICS(NICS),
                .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(LEAVES),.PORTS(PORTS),.LEAF_PANEL(LEAF_PANEL),
                .UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),.PATCH_MM(PATCH_MM),
                .TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM)) row(.up(up[r*LEAVES*UPLINKS+:LEAVES*UPLINKS]));
        end
        rt_scl_spine_row #(.SYSTEM(SYSTEM),.SPINES(SPINES),.PORTS(PORTS)) spine_row(.p(spine_ports));
        rt_rotating_tier_ports #(.SOURCES(ROWS*LEAVES),.DESTINATIONS(SPINES),
            .LINKS_PER_SOURCE(UPLINKS),.PORTS_PER_DESTINATION(PORTS)) spines(
            .source_side(spine_side),.destination_side(spine_ports));
        for(c=0;c<LINKS;c=c+1) begin:spine_cables
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(SPINE_MM)) cable(.a(up[c]),.b(spine_side[c]));
        end
    endgenerate
endmodule

// Composition instantiating rt_scl_hall. Ports: none. Parameters: SYSTEM=0, ROWS=1,
// RACKS=1, NODES=8, NICS=1, COMPUTE_PANEL=8, LEAVES=1, SPINES=1, PORTS=64,
// LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0,
// SPINE_MM=0.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.datacenter.v1" : SYSTEM==1 ? "configured.showcase.summit.datacenter.v1" : "configured.showcase.colossus.datacenter.v1" *)
module rt_scl_datacenter #(
    parameter SYSTEM=0, ROWS=1, RACKS=1, NODES=8, NICS=1, COMPUTE_PANEL=8,
    LEAVES=1, SPINES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, SPINE_MM=0
);
    rt_scl_hall #(.SYSTEM(SYSTEM),.ROWS(ROWS),.RACKS(RACKS),.NODES(NODES),.NICS(NICS),
        .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(LEAVES),.SPINES(SPINES),.PORTS(PORTS),
        .LEAF_PANEL(LEAF_PANEL),.UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),.PATCH_MM(PATCH_MM),
        .TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM),.SPINE_MM(SPINE_MM)) HALL();
endmodule

// Closed-form round-robin tier striping with exactly rt_rotating_tier_ports'
// mapping: attachment (s,k) reaches destination (s+k)%DESTINATIONS. The port
// adds the residual arrivals of earlier sources as an interval overlap (plain
// constant expressions, no per-link function scan), so 264-source tiers
// elaborate within the HDL budget. Ports at each destination are exactly
// 0..arrivals-1, so one module-level guard on the busiest destination,
// (S/D)*L + (S%D)*(L/D) + min(S%D, L%D) arrivals, is the per-link capacity
// check. The port expression is inline: at full Colossus scale a per-link
// localparam or generate branch costs more than the link itself.
module rt_closed_rotating_ports #(
    parameter SOURCES=1, DESTINATIONS=1, LINKS_PER_SOURCE=1,
    parameter PORTS_PER_DESTINATION=1
)(inout wire [SOURCES*LINKS_PER_SOURCE-1:0] source_side,
  inout wire [DESTINATIONS*PORTS_PER_DESTINATION-1:0] destination_side);
    localparam integer D=DESTINATIONS;
    localparam integer L=LINKS_PER_SOURCE;
    localparam integer RL=L%D;
    localparam integer BUSIEST=(SOURCES/D)*L+(SOURCES%D)*(L/D)+
        (SOURCES%D<RL ? SOURCES%D : RL);
    genvar s,k;
    generate
        if(SOURCES<1 || DESTINATIONS<1 || LINKS_PER_SOURCE<1 || PORTS_PER_DESTINATION<1) begin:invalid
            rt_error_invalid_rotating_tier_dimensions fail();
        end else if(BUSIEST>PORTS_PER_DESTINATION) begin:overflow
            rt_error_rotating_tier_port_capacity fail();
        end else begin:valid
            for(s=0;s<SOURCES;s=s+1) begin:sources
                for(k=0;k<LINKS_PER_SOURCE;k=k+1) begin:links
                    // Earlier residual sources x<s%D arrive at destination
                    // (s+k)%D when x lies in the cyclic window ending there of
                    // width RL.
                    assign source_side[s*L+k]=destination_side[((s+k)%D)*PORTS_PER_DESTINATION+
                        (s/D)*L+(s%D)*(L/D)+k/D+(RL==0 ? 0 :
                        (s+k)%D-RL+1>=0 ?
                            ((s%D<(s+k)%D+1 ? s%D : (s+k)%D+1)>(s+k)%D-RL+1 ?
                                (s%D<(s+k)%D+1 ? s%D : (s+k)%D+1)-((s+k)%D-RL+1) : 0) :
                            (s%D<(s+k)%D+1 ? s%D : (s+k)%D+1)+
                                (s%D-((s+k)%D-RL+1+D)>0 ? s%D-((s+k)%D-RL+1+D) : 0))];
                end
            end
        end
    endgenerate
endmodule

// One leaf plane of a planar row: LEAVES leaf racks serving row entries
// 0..ENTRIES-1. Entry c reaches leaf c%LEAVES, port c/LEAVES; entries[c] is
// the leaf panel back position that carries it. Ports UPLINK_PORT.. are uplinks.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.plane.v1" : SYSTEM==1 ? "configured.showcase.summit.plane.v1" : "configured.showcase.colossus.plane.v1" *)
module rt_scl_leaf_plane #(
    parameter PLANE_ORDINAL=-1,SYSTEM=0, ENTRIES=1, LEAVES=1, PORTS=64, LEAF_PANEL=32,
    UPLINK_PORT=32, UPLINKS=32, DROP_MM=0
)(inout wire [ENTRIES-1:0] entries, inout wire [LEAVES*UPLINKS-1:0] up);
    genvar l,j;
    generate
        if(ENTRIES<LEAVES || UPLINK_PORT<(ENTRIES+LEAVES-1)/LEAVES || UPLINK_PORT+UPLINKS>PORTS) begin:invalid
            rt_error_showcase_clos_leaf_plane_dimensions fail();
        end
        for(l=0;l<LEAVES;l=l+1) begin:leaf_racks
            localparam COUNT=(ENTRIES-l+LEAVES-1)/LEAVES;
            wire [PORTS-1:0] p;
            wire [LEAF_PANEL-1:0] back;
            wire [COUNT-1:0] attached;
            rt_scl_leaf_rack #(.SYSTEM(SYSTEM),.PORTS(PORTS),.PANEL(LEAF_PANEL),.LEAF(l),
                .LEAVES(LEAVES),.COUNT(COUNT),.DROP_MM(DROP_MM)) rack(.p(p),.back(back));
            rt_decimal_order_slots #(.FIRST(l),.STEP(LEAVES),.COUNT(COUNT)) order(
                .logical(attached),.physical(back[COUNT-1:0]));
            for(j=0;j<COUNT;j=j+1) begin:attachments
                assign entries[l+j*LEAVES]=attached[j];
            end
            assign up[l*UPLINKS+:UPLINKS]=p[UPLINK_PORT+:UPLINKS];
        end
    endgenerate
endmodule

// Planar row: RACKS compute racks whose NIC k serves leaf plane k. Each
// plane carries every row computer c through a patch, a trunk and a drop.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.row.v1" : SYSTEM==1 ? "configured.showcase.summit.row.v1" : "configured.showcase.colossus.row.v1" *)
module rt_scl_planar_row #(
    parameter SYSTEM=0, RACKS=1, NODES=8, PLANES=1, COMPUTE_PANEL=8, LEAVES=1,
    PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    PATCH_MM=0, TRUNK_MM=0, DROP_MM=0
)(inout wire [PLANES*LEAVES*UPLINKS-1:0] up);
    localparam ENTRIES=RACKS*NODES;
    wire [RACKS*COMPUTE_PANEL-1:0] compute_back;
    wire [PLANES*ENTRIES-1:0] compute_entries, leaf_entries;
    genvar r,p,c;
    generate
        for(r=0;r<RACKS;r=r+1) begin:racks
            rt_scl_compute_rack #(.SYSTEM(SYSTEM),.NODES(NODES),.NICS(PLANES),.PANEL(COMPUTE_PANEL),
                .FIRST(r*NODES),.PATCH_MM(PATCH_MM)) rack(
                .p(compute_back[r*COMPUTE_PANEL+:COMPUTE_PANEL]));
            for(p=0;p<PLANES;p=p+1) begin:blocks
                rt_decimal_order_slots #(.FIRST(r*NODES),.STEP(1),.COUNT(NODES)) order(
                    .logical(compute_entries[p*ENTRIES+r*NODES+:NODES]),
                    .physical(compute_back[r*COMPUTE_PANEL+p*NODES+:NODES]));
            end
        end
        for(p=0;p<PLANES;p=p+1) begin:planes
            rt_scl_leaf_plane #(.PLANE_ORDINAL(p),.SYSTEM(SYSTEM),.ENTRIES(ENTRIES),.LEAVES(LEAVES),.PORTS(PORTS),
                .LEAF_PANEL(LEAF_PANEL),.UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),
                .DROP_MM(DROP_MM)) plane(.entries(leaf_entries[p*ENTRIES+:ENTRIES]),
                .up(up[p*LEAVES*UPLINKS+:LEAVES*UPLINKS]));
        end
        for(c=0;c<PLANES*ENTRIES;c=c+1) begin:trunks
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(TRUNK_MM)) cable(
                .a(compute_entries[c]),.b(leaf_entries[c]));
        end
    endgenerate
endmodule

// One hall plane: its spine row and core row. Leaf l of row r is
// leaf-to-spine source r*LEAVES+l; spine s is spine-to-core source s. Spine
// ports below SPINE_UPLINK_PORT face leaves, the rest face cores.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.plane.v1" : SYSTEM==1 ? "configured.showcase.summit.plane.v1" : "configured.showcase.colossus.plane.v1" *)
module rt_scl_fabric_plane #(
    parameter PLANE_ORDINAL=-1,SYSTEM=0, SOURCES=1, UPLINKS=1, SPINES=1, CORES=1, PORTS=64,
    SPINE_UPLINK_PORT=32, SPINE_MM=0, CORE_MM=0
)(inout wire [SOURCES*UPLINKS-1:0] leaf_up);
    localparam SPINE_UPLINKS=PORTS-SPINE_UPLINK_PORT;
    wire [SPINES*PORTS-1:0] spine_ports;
    wire [CORES*PORTS-1:0] core_ports;
    wire [SPINES*SPINE_UPLINK_PORT-1:0] spine_down;
    wire [SPINES*SPINE_UPLINKS-1:0] spine_up, core_side;
    wire [SOURCES*UPLINKS-1:0] spine_side;
    genvar s,c;
    generate
        rt_scl_spine_row #(.SYSTEM(SYSTEM),.SPINES(SPINES),.PORTS(PORTS)) spine_row(.p(spine_ports));
        rt_scl_core_row #(.SYSTEM(SYSTEM),.CORES(CORES),.PORTS(PORTS)) core_row(.p(core_ports));
        for(s=0;s<SPINES;s=s+1) begin:spine_faces
            assign spine_down[s*SPINE_UPLINK_PORT+:SPINE_UPLINK_PORT]=spine_ports[s*PORTS+:SPINE_UPLINK_PORT];
            assign spine_up[s*SPINE_UPLINKS+:SPINE_UPLINKS]=spine_ports[s*PORTS+SPINE_UPLINK_PORT+:SPINE_UPLINKS];
        end
        rt_closed_rotating_ports #(.SOURCES(SOURCES),.DESTINATIONS(SPINES),
            .LINKS_PER_SOURCE(UPLINKS),.PORTS_PER_DESTINATION(SPINE_UPLINK_PORT)) spines(
            .source_side(spine_side),.destination_side(spine_down));
        rt_closed_rotating_ports #(.SOURCES(SPINES),.DESTINATIONS(CORES),
            .LINKS_PER_SOURCE(SPINE_UPLINKS),.PORTS_PER_DESTINATION(PORTS)) cores(
            .source_side(core_side),.destination_side(core_ports));
        for(c=0;c<SOURCES*UPLINKS;c=c+1) begin:spine_cables
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(SPINE_MM)) cable(.a(leaf_up[c]),.b(spine_side[c]));
        end
        for(c=0;c<SPINES*SPINE_UPLINKS;c=c+1) begin:core_cables
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(CORE_MM)) cable(.a(spine_up[c]),.b(core_side[c]));
        end
    endgenerate
endmodule

// Planar three-tier hall: ROWS planar rows and one fabric plane per NIC.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.hall.v1" : SYSTEM==1 ? "configured.showcase.summit.hall.v1" : "configured.showcase.colossus.hall.v1" *)
module rt_scl_planar_hall #(
    parameter SYSTEM=0, ROWS=1, RACKS=1, NODES=8, PLANES=1, COMPUTE_PANEL=8,
    LEAVES=1, SPINES=1, CORES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    SPINE_UPLINK_PORT=32, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, SPINE_MM=0, CORE_MM=0
);
    localparam ROW_UP=PLANES*LEAVES*UPLINKS;
    localparam PLANE_UP=ROWS*LEAVES*UPLINKS;
    wire [ROWS*ROW_UP-1:0] row_up;
    wire [PLANES*PLANE_UP-1:0] plane_up;
    genvar r,p;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_scl_planar_row #(.SYSTEM(SYSTEM),.RACKS(RACKS),.NODES(NODES),.PLANES(PLANES),
                .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(LEAVES),.PORTS(PORTS),.LEAF_PANEL(LEAF_PANEL),
                .UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),.PATCH_MM(PATCH_MM),
                .TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM)) row(.up(row_up[r*ROW_UP+:ROW_UP]));
            for(p=0;p<PLANES;p=p+1) begin:plane_uplinks
                assign plane_up[p*PLANE_UP+r*LEAVES*UPLINKS+:LEAVES*UPLINKS]=
                    row_up[r*ROW_UP+p*LEAVES*UPLINKS+:LEAVES*UPLINKS];
            end
        end
        for(p=0;p<PLANES;p=p+1) begin:planes
            rt_scl_fabric_plane #(.PLANE_ORDINAL(p),.SYSTEM(SYSTEM),.SOURCES(ROWS*LEAVES),.UPLINKS(UPLINKS),
                .SPINES(SPINES),.CORES(CORES),.PORTS(PORTS),.SPINE_UPLINK_PORT(SPINE_UPLINK_PORT),
                .SPINE_MM(SPINE_MM),.CORE_MM(CORE_MM)) plane(.leaf_up(plane_up[p*PLANE_UP+:PLANE_UP]));
        end
    endgenerate
endmodule

// Composition instantiating rt_scl_planar_hall. Ports: none. Parameters: SYSTEM=0,
// ROWS=1, RACKS=1, NODES=8, PLANES=1, COMPUTE_PANEL=8, LEAVES=1, SPINES=1, CORES=1,
// PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32, SPINE_UPLINK_PORT=32,
// PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, SPINE_MM=0, CORE_MM=0.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.datacenter.v1" : SYSTEM==1 ? "configured.showcase.summit.datacenter.v1" : "configured.showcase.colossus.datacenter.v1" *)
module rt_scl_planar_datacenter #(
    parameter SYSTEM=0, ROWS=1, RACKS=1, NODES=8, PLANES=1, COMPUTE_PANEL=8,
    LEAVES=1, SPINES=1, CORES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32, UPLINKS=32,
    SPINE_UPLINK_PORT=32, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, SPINE_MM=0, CORE_MM=0
);
    rt_scl_planar_hall #(.SYSTEM(SYSTEM),.ROWS(ROWS),.RACKS(RACKS),.NODES(NODES),.PLANES(PLANES),
        .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(LEAVES),.SPINES(SPINES),.CORES(CORES),.PORTS(PORTS),
        .LEAF_PANEL(LEAF_PANEL),.UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),
        .SPINE_UPLINK_PORT(SPINE_UPLINK_PORT),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM),
        .DROP_MM(DROP_MM),.SPINE_MM(SPINE_MM),.CORE_MM(CORE_MM)) HALL();
endmodule

// COUNT parallel source-authored fibers a[i]-b[i]. Grouping a stripe's cables
// per source keeps every elaborated module small at full Colossus scale.
module rt_scl_fiber_group #(parameter SYSTEM=0, COUNT=1, LENGTH_MM=0)(
    inout wire [COUNT-1:0] a, b);
    genvar i;
    generate
        for(i=0;i<COUNT;i=i+1) begin:fibers
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(LENGTH_MM)) cable(.a(a[i]),.b(b[i]));
        end
    endgenerate
endmodule

// One plane of a multi-hall hall: its spine row and core row. The devices are
// wired by the datacenter, because plane p spans the same plane of every hall.
// Spine ports below SPINE_UPLINK_PORT face leaves (spine_down), the rest face
// cores (spine_up).
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.plane.v1" : SYSTEM==1 ? "configured.showcase.summit.plane.v1" : "configured.showcase.colossus.plane.v1" *)
module rt_scl_hall_plane #(parameter PLANE_ORDINAL=-1,SYSTEM=0, SPINES=1, CORES=1, PORTS=64, SPINE_UPLINK_PORT=32)(
    inout wire [SPINES*SPINE_UPLINK_PORT-1:0] spine_down,
    inout wire [SPINES*(PORTS-SPINE_UPLINK_PORT)-1:0] spine_up,
    inout wire [CORES*PORTS-1:0] core_ports);
    localparam SPINE_UPLINKS=PORTS-SPINE_UPLINK_PORT;
    wire [SPINES*PORTS-1:0] spine_ports;
    genvar s;
    generate
        rt_scl_spine_row #(.SYSTEM(SYSTEM),.SPINES(SPINES),.PORTS(PORTS)) spine_row(.p(spine_ports));
        rt_scl_core_row #(.SYSTEM(SYSTEM),.CORES(CORES),.PORTS(PORTS)) core_row(.p(core_ports));
        for(s=0;s<SPINES;s=s+1) begin:spine_faces
            assign spine_down[s*SPINE_UPLINK_PORT+:SPINE_UPLINK_PORT]=spine_ports[s*PORTS+:SPINE_UPLINK_PORT];
            assign spine_up[s*SPINE_UPLINKS+:SPINE_UPLINKS]=spine_ports[s*PORTS+SPINE_UPLINK_PORT+:SPINE_UPLINKS];
        end
    endgenerate
endmodule

// One hall of a multi-hall planar datacenter: ROWS planar rows of RACKS compute
// racks (the last row holds LAST_RACKS), LEAVES leaves per row plane (LAST_LEAVES
// in the last row), and one device-only plane per NIC. Every port is
// plane-major: leaf_up then row, leaf and uplink; spine_down and spine_up then
// spine and port; core_ports then core and port.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.hall.v1" : SYSTEM==1 ? "configured.showcase.summit.hall.v1" : "configured.showcase.colossus.hall.v1" *)
module rt_scl_multihall_hall #(
    parameter SYSTEM=0, ROWS=1, RACKS=1, LAST_RACKS=1, NODES=8, PLANES=1, COMPUTE_PANEL=8,
    LEAVES=1, LAST_LEAVES=1, SPINES=1, CORES=1, PORTS=64, LEAF_PANEL=32, UPLINK_PORT=32,
    UPLINKS=32, SPINE_UPLINK_PORT=32, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0
)(inout wire [PLANES*((ROWS-1)*LEAVES+LAST_LEAVES)*UPLINKS-1:0] leaf_up,
  inout wire [PLANES*SPINES*SPINE_UPLINK_PORT-1:0] spine_down,
  inout wire [PLANES*SPINES*(PORTS-SPINE_UPLINK_PORT)-1:0] spine_up,
  inout wire [PLANES*CORES*PORTS-1:0] core_ports);
    localparam PLANE_UP=((ROWS-1)*LEAVES+LAST_LEAVES)*UPLINKS;
    localparam DOWN=SPINES*SPINE_UPLINK_PORT;
    localparam UP=SPINES*(PORTS-SPINE_UPLINK_PORT);
    genvar r,p;
    generate
        if(ROWS<1 || LAST_RACKS<1 || LAST_RACKS>RACKS || LAST_LEAVES>LEAVES) begin:invalid
            rt_error_showcase_clos_multihall_hall_dimensions fail();
        end
        for(r=0;r<ROWS;r=r+1) begin:rows
            localparam ROW_RACKS=r==ROWS-1 ? LAST_RACKS : RACKS;
            localparam ROW_LEAVES=r==ROWS-1 ? LAST_LEAVES : LEAVES;
            wire [PLANES*ROW_LEAVES*UPLINKS-1:0] up;
            rt_scl_planar_row #(.SYSTEM(SYSTEM),.RACKS(ROW_RACKS),.NODES(NODES),.PLANES(PLANES),
                .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(ROW_LEAVES),.PORTS(PORTS),.LEAF_PANEL(LEAF_PANEL),
                .UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),.PATCH_MM(PATCH_MM),
                .TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM)) row(.up(up));
            for(p=0;p<PLANES;p=p+1) begin:plane_uplinks
                assign leaf_up[p*PLANE_UP+r*LEAVES*UPLINKS+:ROW_LEAVES*UPLINKS]=
                    up[p*ROW_LEAVES*UPLINKS+:ROW_LEAVES*UPLINKS];
            end
        end
        for(p=0;p<PLANES;p=p+1) begin:planes
            rt_scl_hall_plane #(.PLANE_ORDINAL(p),.SYSTEM(SYSTEM),.SPINES(SPINES),.CORES(CORES),.PORTS(PORTS),
                .SPINE_UPLINK_PORT(SPINE_UPLINK_PORT)) plane(
                .spine_down(spine_down[p*DOWN+:DOWN]),.spine_up(spine_up[p*UP+:UP]),
                .core_ports(core_ports[p*CORES*PORTS+:CORES*PORTS]));
        end
    endgenerate
endmodule

// The leaf-to-spine and spine-to-core stripes of one plane across every hall,
// in hall order: SOURCES leaves of UPLINKS uplinks reach DESTINATIONS spines
// through the closed rotating mapping, and the spines' uplinks reach CORES
// cores the same way. Cables are grouped per source.
module rt_scl_multihall_plane_fabric #(
    parameter SYSTEM=0, SOURCES=1, UPLINKS=1, DESTINATIONS=1, CORES=1, PORTS=64,
    SPINE_UPLINK_PORT=32, SPINE_MM=0, CORE_MM=0
)(inout wire [SOURCES*UPLINKS-1:0] leaf_up,
  inout wire [DESTINATIONS*SPINE_UPLINK_PORT-1:0] spine_down,
  inout wire [DESTINATIONS*(PORTS-SPINE_UPLINK_PORT)-1:0] spine_up,
  inout wire [CORES*PORTS-1:0] core_ports);
    localparam SPINE_UPLINKS=PORTS-SPINE_UPLINK_PORT;
    wire [SOURCES*UPLINKS-1:0] spine_side;
    wire [DESTINATIONS*SPINE_UPLINKS-1:0] core_side;
    genvar s;
    generate
        rt_closed_rotating_ports #(.SOURCES(SOURCES),.DESTINATIONS(DESTINATIONS),
            .LINKS_PER_SOURCE(UPLINKS),.PORTS_PER_DESTINATION(SPINE_UPLINK_PORT)) spines(
            .source_side(spine_side),.destination_side(spine_down));
        rt_closed_rotating_ports #(.SOURCES(DESTINATIONS),.DESTINATIONS(CORES),
            .LINKS_PER_SOURCE(SPINE_UPLINKS),.PORTS_PER_DESTINATION(PORTS)) cores(
            .source_side(core_side),.destination_side(core_ports));
        for(s=0;s<SOURCES;s=s+1) begin:spine_cables
            rt_scl_fiber_group #(.SYSTEM(SYSTEM),.COUNT(UPLINKS),.LENGTH_MM(SPINE_MM)) cables(
                .a(leaf_up[s*UPLINKS+:UPLINKS]),.b(spine_side[s*UPLINKS+:UPLINKS]));
        end
        for(s=0;s<DESTINATIONS;s=s+1) begin:core_cables
            rt_scl_fiber_group #(.SYSTEM(SYSTEM),.COUNT(SPINE_UPLINKS),.LENGTH_MM(CORE_MM)) cables(
                .a(spine_up[s*SPINE_UPLINKS+:SPINE_UPLINKS]),.b(core_side[s*SPINE_UPLINKS+:SPINE_UPLINKS]));
        end
    endgenerate
endmodule

// Multi-hall planar datacenter: HALLS halls of ROWS rows. The first LONG_HALLS
// halls end in a LONG_LAST-rack row, the rest in a SHORT_LAST-rack row. Each
// row plane has ceil(row entries / UPLINK_PORT) leaves, and every hall must
// have the same leaf count, so hall h's plane-p leaves are plane sources
// h*HALL_LEAVES.. (hall, row, leaf order). Plane p's spines and cores span
// every hall in hall order; the per-hall faces are gathered plane-major.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.datacenter.v1" : SYSTEM==1 ? "configured.showcase.summit.datacenter.v1" : "configured.showcase.colossus.datacenter.v1" *)
module rt_scl_multihall_datacenter #(
    parameter SYSTEM=0, HALLS=1, LONG_HALLS=1, ROWS=1, RACKS=1, LONG_LAST=1, SHORT_LAST=1,
    NODES=8, PLANES=1, COMPUTE_PANEL=8, SPINES=1, CORES=1, PORTS=64, LEAF_PANEL=32,
    UPLINK_PORT=32, UPLINKS=32, SPINE_UPLINK_PORT=32, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0,
    SPINE_MM=0, CORE_MM=0
);
    localparam LEAVES=(RACKS*NODES+UPLINK_PORT-1)/UPLINK_PORT;
    localparam LONG_LEAVES=(LONG_LAST*NODES+UPLINK_PORT-1)/UPLINK_PORT;
    localparam SHORT_LEAVES=(SHORT_LAST*NODES+UPLINK_PORT-1)/UPLINK_PORT;
    localparam HALL_LEAVES=(ROWS-1)*LEAVES+LONG_LEAVES;
    localparam LEAF_UP=HALL_LEAVES*UPLINKS;
    localparam DOWN=SPINES*SPINE_UPLINK_PORT;
    localparam UP=SPINES*(PORTS-SPINE_UPLINK_PORT);
    localparam CORE=CORES*PORTS;
    // Plane-major across halls: plane p, then hall h.
    wire [PLANES*HALLS*LEAF_UP-1:0] leaf_up;
    wire [PLANES*HALLS*DOWN-1:0] spine_down;
    wire [PLANES*HALLS*UP-1:0] spine_up;
    wire [PLANES*HALLS*CORE-1:0] core_ports;
    genvar h,p;
    generate
        if(HALLS<1 || LONG_HALLS<1 || LONG_HALLS>HALLS || LONG_LEAVES!=SHORT_LEAVES ||
                SHORT_LAST>LONG_LAST || SPINE_UPLINK_PORT<UPLINKS || SPINE_UPLINK_PORT>=PORTS) begin:invalid
            rt_error_showcase_clos_multihall_dimensions fail();
        end
        for(h=0;h<HALLS;h=h+1) begin:halls
            wire [PLANES*LEAF_UP-1:0] hall_leaf_up;
            wire [PLANES*DOWN-1:0] hall_spine_down;
            wire [PLANES*UP-1:0] hall_spine_up;
            wire [PLANES*CORE-1:0] hall_core_ports;
            rt_scl_multihall_hall #(.SYSTEM(SYSTEM),.ROWS(ROWS),.RACKS(RACKS),
                .LAST_RACKS(h<LONG_HALLS ? LONG_LAST : SHORT_LAST),.NODES(NODES),.PLANES(PLANES),
                .COMPUTE_PANEL(COMPUTE_PANEL),.LEAVES(LEAVES),.LAST_LEAVES(LONG_LEAVES),
                .SPINES(SPINES),.CORES(CORES),.PORTS(PORTS),.LEAF_PANEL(LEAF_PANEL),
                .UPLINK_PORT(UPLINK_PORT),.UPLINKS(UPLINKS),.SPINE_UPLINK_PORT(SPINE_UPLINK_PORT),
                .PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM)) hall(
                .leaf_up(hall_leaf_up),.spine_down(hall_spine_down),.spine_up(hall_spine_up),
                .core_ports(hall_core_ports));
            for(p=0;p<PLANES;p=p+1) begin:faces
                assign leaf_up[(p*HALLS+h)*LEAF_UP+:LEAF_UP]=hall_leaf_up[p*LEAF_UP+:LEAF_UP];
                assign spine_down[(p*HALLS+h)*DOWN+:DOWN]=hall_spine_down[p*DOWN+:DOWN];
                assign spine_up[(p*HALLS+h)*UP+:UP]=hall_spine_up[p*UP+:UP];
                assign core_ports[(p*HALLS+h)*CORE+:CORE]=hall_core_ports[p*CORE+:CORE];
            end
        end
        for(p=0;p<PLANES;p=p+1) begin:fabric
            rt_scl_multihall_plane_fabric #(.SYSTEM(SYSTEM),.SOURCES(HALLS*HALL_LEAVES),
                .UPLINKS(UPLINKS),.DESTINATIONS(HALLS*SPINES),.CORES(HALLS*CORES),.PORTS(PORTS),
                .SPINE_UPLINK_PORT(SPINE_UPLINK_PORT),.SPINE_MM(SPINE_MM),.CORE_MM(CORE_MM)) plane(
                .leaf_up(leaf_up[p*HALLS*LEAF_UP+:HALLS*LEAF_UP]),
                .spine_down(spine_down[p*HALLS*DOWN+:HALLS*DOWN]),
                .spine_up(spine_up[p*HALLS*UP+:HALLS*UP]),
                .core_ports(core_ports[p*HALLS*CORE+:HALLS*CORE]));
        end
    endgenerate
endmodule
