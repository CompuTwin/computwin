// GB200 single-hall leaf fabric: 32 lane planes (four NICs x eight 100G lanes),
// one leaf per plane, two leaves per leaf rack, four spines per plane.
// Configured translation of examples/reference/nvidia/gb200-nvl72/
// gb200_single_hall_leaf.intent.yaml; no vendor SKU, density or deployment claim.
//
// Ordinals: tray ordinal o = rack*18 + tray (0..179) and lane n (0..31, the plane).
// Lane n of tray o reaches leaf n%2 of leaf rack n/2 on lane port o.
// Panel positions follow the original's decimal (string) ordering:
//  - compute panel: face k of tray t sits at block LANE_FACE(k) (faces ranked by
//    their first lane in decimal lane order: 0,2,3,4,5,6,7,1) and rank
//    TRAY(o) inside the block (trays in decimal order of o within the rack);
//  - leaf panel: leaf face j (lane ports 4j..4j+3) of leaf l sits at
//    l*45 + LEAF_FACE(j) (faces ranked by their first ordinal in decimal order).
// Breakout panels fan front face lane i to back position 4*position+i.

// NVL72 rack: 18 trays below nine NVSwitch trays. GPU g of tray t, link s*2+l,
// reaches switch tray s port (LOCAL(t)*4+g)*2+l: two link ordinals per GPU/tray
// pair, with switch ports allotted to trays in the original's decimal order of
// tray names (0,1,10..17,2..9).
(* rt_spec="gb200.single_hall.compute_rack.v1" *)
module rt_gb200sh_compute_rack #(parameter RACK_ORDINAL=0)(inout wire [575:0] fabric);
    localparam ORDER_N=RACK_ORDINAL*18+18;
    localparam ORDER_FACES=8;
    `include "gb200_single_hall_order.vh"
    localparam [ORDER_N*8-1:0] TRAY=rt_gb200sh_block_ranks(ORDER_N,18);
    localparam [ORDER_N*8-1:0] LOCAL=rt_gb200sh_block_ranks(18,18);
    localparam [ORDER_FACES*8-1:0] LANE_FACE=rt_gb200sh_face_ranks(32,4);
    wire [575:0] nics,front;
    wire [1295:0] gpu_links,tray_ports;
    rt_gb200sh_compute_panel panel(.front(front),.back(fabric));
    genvar t,s,g,l,k;
    for(t=0;t<18;t=t+1) begin:computers
        rt_gb200sh_computer unit(.uplink(nics[t*32+:32]),.nvlink(gpu_links[t*72+:72]));
    end
    for(s=0;s<9;s=s+1) begin:trays rt_gb200sh_nvswitch_tray unit(.p(tray_ports[s*144+:144])); end
    for(t=0;t<18;t=t+1) begin:nvlink_trays
        for(g=0;g<4;g=g+1) begin:gpus
            for(s=0;s<9;s=s+1) begin:trays
                for(l=0;l<2;l=l+1) begin:ordinals
                    rt_gb200sh_incidence link(.a(gpu_links[(t*4+g)*18+s*2+l]),
                        .b(tray_ports[s*144+(LOCAL[t*8+:8]*4+g)*2+l]));
                end
            end
        end
    end
    for(t=0;t<18;t=t+1) begin:patch_trays
        for(k=0;k<8;k=k+1) begin:faces
            rt_gb200sh_patch #(.LENGTH_MM(1000)) cable(.a(nics[t*32+k*4+:4]),
                .b(front[(LANE_FACE[k*8+:8]*18+TRAY[(RACK_ORDINAL*18+t)*8+:8])*4+:4]));
        end
    end
endmodule

// Leaf rack: leaf l downlink face j patches to panel front l*45+LEAF_FACE(j);
// uplink lanes 256..435 of each leaf are exported to the hall.
(* rt_spec="gb200.single_hall.leaf_rack.v1" *)
module rt_gb200sh_leaf_rack(inout wire [359:0] down,inout wire [359:0] up);
    localparam ORDER_N=180;
    localparam ORDER_FACES=45;
    `include "gb200_single_hall_order.vh"
    localparam [ORDER_FACES*8-1:0] LEAF_FACE=rt_gb200sh_face_ranks(180,4);
    wire [359:0] front;
    wire [1023:0] ports;
    rt_gb200sh_leaf_panel panel(.front(front),.back(down));
    genvar l,j,u;
    for(l=0;l<2;l=l+1) begin:leaves
        rt_gb200sh_leaf unit(.p(ports[l*512+:512]));
        for(u=0;u<180;u=u+1) begin:uplinks assign up[l*180+u]=ports[l*512+256+u]; end
        for(j=0;j<45;j=j+1) begin:patches
            rt_gb200sh_patch #(.LENGTH_MM(1000)) cable(.a(ports[l*512+j*4+:4]),
                .b(front[(l*45+LEAF_FACE[j*8+:8])*4+:4]));
        end
    end
endmodule

// Composition bound to spec `gb200.single_hall.spine_rack.v1` instantiating
// rt_gb200sh_spine. Ports: inout [2047:0] p.
(* rt_spec="gb200.single_hall.spine_rack.v1" *)
module rt_gb200sh_spine_rack(inout wire [2047:0] p);
    genvar s;
    for(s=0;s<4;s=s+1) begin:spines rt_gb200sh_spine unit(.p(p[s*512+:512])); end
endmodule

// One row: ten compute racks and sixteen leaf racks. Lane n of tray o runs a 6m
// LC trunk from compute panel back 4*(LANE_FACE(n/4)*18+TRAY(o))+n%4 to leaf rack
// n/2 panel back 4*((n%2)*45+LEAF_FACE(o/4))+o%4.
(* rt_spec="gb200.single_hall.scope.row.v1" *)
module rt_gb200sh_row #(parameter TRUNK_MM=6000)(inout wire [5759:0] up);
    localparam ORDER_N=180;
    localparam ORDER_FACES=45;
    `include "gb200_single_hall_order.vh"
    localparam [ORDER_N*8-1:0] TRAY=rt_gb200sh_block_ranks(180,18);
    localparam [ORDER_FACES*8-1:0] LANE_FACE=rt_gb200sh_face_ranks(32,4);
    localparam [ORDER_FACES*8-1:0] LEAF_FACE=rt_gb200sh_face_ranks(180,4);
    wire [5759:0] compute_back,leaf_back;
    genvar r,k,o,n;
    for(r=0;r<10;r=r+1) begin:racks
        rt_gb200sh_compute_rack #(.RACK_ORDINAL(r)) unit(.fabric(compute_back[r*576+:576]));
    end
    for(k=0;k<16;k=k+1) begin:leaf_racks
        rt_gb200sh_leaf_rack unit(.down(leaf_back[k*360+:360]),.up(up[k*360+:360]));
    end
    for(o=0;o<180;o=o+1) begin:trays
        for(n=0;n<32;n=n+1) begin:lanes
            rt_gb200sh_fiber #(.LENGTH_MM(TRUNK_MM)) trunk(
                .a(compute_back[(o/18)*576+(LANE_FACE[(n/4)*8+:8]*18+TRAY[o*8+:8])*4+n%4]),
                .b(leaf_back[(n/2)*360+((n%2)*45+LEAF_FACE[(o/4)*8+:8])*4+o%4]));
        end
    end
endmodule

// Composition bound to spec `gb200.single_hall.scope.row.v1` instantiating
// rt_gb200sh_spine_rack. Ports: inout [2047:0] p.
(* rt_spec="gb200.single_hall.scope.row.v1" *)
module rt_gb200sh_spine_row(inout wire [2047:0] p);
    rt_gb200sh_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `gb200.single_hall.scope.plane.v1` instantiating
// rt_gb200sh_spine_row. Ports: inout [2047:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="gb200.single_hall.scope.plane.v1" *)
module rt_gb200sh_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [2047:0] p);
    rt_gb200sh_spine_row spine_row(.p(p));
endmodule

// Leaf uplink face m (lanes 256+4m..) of plane p's leaf reaches one spine face
// with a 15m MPO8 assembly. Decoded from the original's planar allocation:
// faces 0..11 go to spine 0 and then eleven faces to each of spines 1..3; the
// face's first lane j inside that spine block lands on spine lane j<16 ? j : j+64.
(* rt_spec="gb200.single_hall.scope.hall.v1" *)
module rt_gb200sh_hall #(parameter ROWS=1,RACKS=10,TRUNK_MM=6000,UPLINK_MM=15000);
    if(ROWS!=1 || RACKS!=10) begin:invalid_dimensions
        rt_error_gb200_single_hall_dimensions_outside_original_evidence fail();
    end
    function integer spine_of; input integer m;
        spine_of=m<12 ? 0 : 1+(m-12)/11;
    endfunction
    function integer spine_lane; input integer m;
        integer j;
        begin
            j=m<12 ? m*4 : ((m-12)%11)*4;
            spine_lane=j<16 ? j : j+64;
        end
    endfunction
    wire [5759:0] up;
    genvar r,p,m;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_gb200sh_row #(.TRUNK_MM(TRUNK_MM)) row(.up(up));
    end
    for(p=0;p<32;p=p+1) begin:planes
        wire [2047:0] spine_ports;
        rt_gb200sh_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spine_ports));
        for(m=0;m<45;m=m+1) begin:uplinks
            rt_gb200sh_patch #(.LENGTH_MM(UPLINK_MM)) cable(
                .a(up[(p/2)*360+(p%2)*180+m*4+:4]),
                .b(spine_ports[spine_of(m)*512+spine_lane(m)+:4]));
        end
    end
endmodule

// Composition bound to spec `gb200.single_hall.scope.datacenter.v1` instantiating
// rt_gb200sh_hall. Ports: none. Parameters: ROWS=1, RACKS=10, TRUNK_MM=6000,
// UPLINK_MM=15000.
(* rt_spec="gb200.single_hall.scope.datacenter.v1" *)
module rt_gb200sh_datacenter #(parameter ROWS=1,RACKS=10,TRUNK_MM=6000,UPLINK_MM=15000);
    rt_gb200sh_hall #(.ROWS(ROWS),.RACKS(RACKS),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule
