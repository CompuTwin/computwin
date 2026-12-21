// Full authored defaults. Reduced tests override only population parameters.
// One 2-tier, lane-shuffled leaf-spine fabric per plane across the whole datacenter
// (RT-ARCH-814 decisions 18 to 25); see README.md for the arithmetic and the closed forms.
module design #(parameter HALLS=64, FLOORS=4, ROWS_PER_HALL=16, RACKS_PER_ROW=16, FLOOR_SCOPE=0);
    hs_datacenter #(.HALLS(HALLS),.FLOORS(FLOORS),.ROWS(ROWS_PER_HALL),.RACKS(RACKS_PER_ROW),.FLOOR_SCOPE(FLOOR_SCOPE)) DC();
endmodule
// HALLS compute halls on FLOORS floors and FLOORS spine halls (one per floor, stacked in the core).
// A hall's far trunk ends are ordered [spine hall][plane][quad][spine-hall trunk][fiber]; the spine
// hall trunk index is (4/FLOORS)*uplink + jp, S = (4/FLOORS)*UPLINKS of them per quad.
(* rt_spec="hyperscale.scope.datacenter.v1" *)
module hs_datacenter #(parameter HALLS=64,FLOORS=4,ROWS=16,RACKS=16,FLOOR_SCOPE=0,
    LEAVES_PER_ROW=2*((RACKS*18+63)/64),
    UPLINKS=(RACKS*18+LEAVES_PER_ROW-1)/LEAVES_PER_ROW,
    QUADS_PER_HALL=(ROWS/2)*(LEAVES_PER_ROW/2),
    SLICE=4*QUADS_PER_HALL*((4/FLOORS)*UPLINKS)*4);
    genvar f,h,d,s;
    generate
        if(RACKS!=1 && RACKS!=2 && RACKS!=4 && RACKS!=16 && RACKS!=19 && RACKS!=22 && RACKS!=25 && RACKS!=29) begin:bad_racks
            rt_error_hs_racks_per_row_unsupported_admitted_are_1_2_4_16_19_22_25_and_29 guard();
        end
        if(FLOORS!=1 && FLOORS!=2 && FLOORS!=4) begin:bad_floors
            rt_error_hs_floors_must_divide_the_four_lanes_of_a_port guard();
        end
        if(HALLS%FLOORS!=0) begin:bad_halls
            rt_error_hs_halls_must_divide_over_floors guard();
        end
        if((FLOORS>1 || FLOOR_SCOPE ? HALLS/FLOORS : HALLS)>16) begin:too_many_halls
            rt_error_hs_at_most_16_halls_per_floor_around_the_core guard();
        end
    endgenerate
    // Trunk far ends of every compute hall, per spine hall: [spine hall][hall][SLICE].
    wire [FLOORS*HALLS*SLICE-1:0] trunks;
    generate
        if(FLOORS>1 || FLOOR_SCOPE) begin:multi_floor
            for(f=0;f<FLOORS;f=f+1) begin:floors
                wire [FLOORS*(HALLS/FLOORS)*SLICE-1:0] far;
                hs_floor #(.HALLS(HALLS/FLOORS),.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(FLOORS),.SLICE(SLICE)) level(.trunks(far));
                for(s=0;s<FLOORS;s=s+1) begin:spine_halls
                    assign trunks[(s*HALLS+f*(HALLS/FLOORS))*SLICE+:(HALLS/FLOORS)*SLICE]=far[s*(HALLS/FLOORS)*SLICE+:(HALLS/FLOORS)*SLICE];
                end
            end
        end else begin:single_floor
            for(h=0;h<HALLS;h=h+1) begin:halls
                wire [SLICE-1:0] far;
                hs_hall #(.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(1)) hall(.trunks(far));
                assign trunks[h*SLICE+:SLICE]=far;
            end
        end
        for(s=0;s<FLOORS;s=s+1) begin:spine_halls
            hs_spine_hall #(.UPLINKS(UPLINKS),.QUADS_PER_HALL(QUADS_PER_HALL),.HALLS(HALLS),.SPINE_HALLS(FLOORS)) hall(.trunks(trunks[s*HALLS*SLICE+:HALLS*SLICE]));
        end
    endgenerate
endmodule
(* rt_spec="hyperscale.scope.floor.v1" *)
module hs_floor #(parameter HALLS=16,ROWS=16,RACKS=16,SPINE_HALLS=4,SLICE=1)(inout wire [SPINE_HALLS*HALLS*SLICE-1:0] trunks);
    genvar h,s;
    generate
        if(HALLS>16) begin:too_many_halls
            rt_error_hs_at_most_16_halls_per_floor_around_the_core guard();
        end
    endgenerate
    generate for(h=0;h<HALLS;h=h+1) begin:halls
        wire [SPINE_HALLS*SLICE-1:0] far;
        hs_hall #(.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(SPINE_HALLS)) hall(.trunks(far));
        for(s=0;s<SPINE_HALLS;s=s+1) begin:spine_halls
            assign trunks[(s*HALLS+h)*SLICE+:SLICE]=far[s*SLICE+:SLICE];
        end
    end endgenerate
endmodule
// One compute hall: ROWS rows (even), a set of leaves per row and plane, and per row pair, plane and
// uplink index one end-of-row shuffle shelf of HALF parts, held by two shuffle racks of the pair and
// plane (even uplink indexes in rack 0, odd in rack 1). A shelf is a position in the lane mapping,
// not a physical unit: the parts of a rack sit in module trays of 4 (hs_shuffle_rack). The hall
// holds no spine.
//   leaf l of a row: i = 2*(row%2) + l/HALF (input face of the shuffle part), quad q = HALF*pair + l%HALF
(* rt_spec="hyperscale.scope.hall.v1" *)
module hs_hall #(parameter ROWS=16,RACKS=16,SPINE_HALLS=4,
    // Shared8-switch racks interleave4 planes: even leaf count in each row.
    LEAVES_PER_ROW=2*((RACKS*18+63)/64),
    LEAVES=ROWS*LEAVES_PER_ROW,
    UPLINKS=(RACKS*18+LEAVES_PER_ROW-1)/LEAVES_PER_ROW,
    HALF=LEAVES_PER_ROW/2,
    PAIRS=ROWS/2,
    QUADS=PAIRS*HALF,
    SPINES=(4/SPINE_HALLS)*UPLINKS)(inout wire [4*QUADS*SPINES*SPINE_HALLS*4-1:0] trunks);
    wire [4*LEAVES*128-1:0] leaf_ports;
    genvar r,p,q,k,s,a,i,j;
    generate
        if(RACKS!=1 && RACKS!=2 && RACKS!=4 && RACKS!=16 && RACKS!=19 && RACKS!=22 && RACKS!=25 && RACKS!=29) begin:bad_racks
            rt_error_hs_racks_per_row_unsupported_admitted_are_1_2_4_16_19_22_25_and_29 guard();
        end
        if(ROWS%2!=0) begin:bad_rows
            rt_error_hs_rows_per_hall_must_be_even guard();
        end
        if(LEAVES_PER_ROW%2!=0) begin:bad_leaves
            rt_error_hs_leaves_per_row_must_be_even guard();
        end
        if(UPLINKS<2) begin:few_uplinks
            rt_error_hs_uplinks_per_leaf_below_two guard();
        end
        if(UPLINKS>32) begin:many_uplinks
            rt_error_hs_uplinks_per_leaf_above_the_32_ports_of_a_leaf guard();
        end
        for(r=0;r<ROWS;r=r+1) begin:rows
            wire [4*LEAVES_PER_ROW*128-1:0] row_ports;
            hs_row #(.RACKS(RACKS),.LEAVES(LEAVES_PER_ROW)) row(.uplinks(row_ports));
            for(p=0;p<4;p=p+1) begin:planes
                assign leaf_ports[(p*LEAVES+r*LEAVES_PER_ROW)*128+:LEAVES_PER_ROW*128]=row_ports[p*LEAVES_PER_ROW*128+:LEAVES_PER_ROW*128];
            end
        end
        for(q=0;q<PAIRS;q=q+1) begin:pairs
            for(p=0;p<4;p=p+1) begin:planes
                for(k=0;k<2;k=k+1) begin:racks
                    localparam SHELVES=(UPLINKS+1-k)/2;
                    wire [SHELVES*HALF*16-1:0] leaf_side;
                    wire [SHELVES*HALF*16-1:0] far_side;
                    hs_shuffle_rack #(.SHELVES(SHELVES),.HALF(HALF),.SPINE_HALLS(SPINE_HALLS)) rack(.leaf(leaf_side),.far(far_side));
                    for(s=0;s<SHELVES;s=s+1) begin:shelves
                        for(a=0;a<HALF;a=a+1) begin:quads
                            for(i=0;i<4;i=i+1) begin:faces
                                assign leaf_side[(s*HALF+a)*16+i*4+:4]=leaf_ports[(p*LEAVES+(2*q+i/2)*LEAVES_PER_ROW+(i%2)*HALF+a)*128+(2*s+k)*4+:4];
                            end
                            for(j=0;j<4;j=j+1) begin:trunk_ends
                                assign trunks[((((j%SPINE_HALLS)*4+p)*QUADS+HALF*q+a)*SPINES+(4/SPINE_HALLS)*(2*s+k)+j/SPINE_HALLS)*4+:4]=far_side[(s*HALF+a)*16+j*4+:4];
                            end
                        end
                    end
                end
            end
        end
    endgenerate
endmodule
// A rack of end-of-row shuffle parts: SHELVES*HALF of them, part p = s*HALF + a for shelf s (uplink
// index) and quad a, in module trays of 4 consecutive parts (the manufactured configuration of
// decision 28, hyperscale.shuffle_tray_1u4.v1). Its leaf side is [part][face i][lane], its far side
// is [part][trunk j][fiber]; tray t holds parts 4t..4t+3 (the last tray may hold fewer). The rack
// has RACK_UNITS units and one tray per unit: the constraints script stacks trays from U1.
(* rt_spec="hyperscale.shuffle_rack.v1" *)
module hs_shuffle_rack #(parameter SHELVES=15,HALF=5,SPINE_HALLS=4,RACK_UNITS=48,
    PARTS=SHELVES*HALF,TRAYS=(PARTS+3)/4)(inout wire [PARTS*16-1:0] leaf,inout wire [PARTS*16-1:0] far);
    genvar t;
    generate
        if(TRAYS>RACK_UNITS) begin:too_many_trays
            rt_error_hs_shuffle_rack_trays_exceed_the_rack_height guard();
        end
        for(t=0;t<TRAYS;t=t+1) begin:trays
            localparam POPULATED=(PARTS-4*t<4 ? PARTS-4*t : 4);
            hs_shuffle_tray #(.POPULATED(POPULATED),.SPINE_HALLS(SPINE_HALLS)) tray(
                .leaf(leaf[t*4*16+:POPULATED*16]),.far(far[t*4*16+:POPULATED*16]));
        end
    endgenerate
endmodule
// A shuffle tray: POPULATED (at most the tray's 4 positions) shuffle parts side by side, each with a
// 4-lane patch cable from the port of each of its quad's four leaves to its front face, and a 4-lane
// trunk on each back face. Lane y of front face i leaves on back face j=(i+y)%4 at position i;
// trunk j goes to spine hall j%SPINE_HALLS as that hall's trunk jp=j/SPINE_HALLS. A part's position
// in the tray is its place among the tray's parts, in order (slots[k] holds position k).
(* rt_spec="hyperscale.shuffle_tray_1u4.v1" *)
module hs_shuffle_tray #(parameter POPULATED=4,SPINE_HALLS=4,PATCH_MM=15000,TRUNK_MM=200000)(inout wire [POPULATED*16-1:0] leaf,inout wire [POPULATED*16-1:0] far);
    genvar k,i,j;
    generate for(k=0;k<POPULATED;k=k+1) begin:slots
        wire [15:0] front,back;
        hs_shuffle part(.front(front),.back(back));
        for(i=0;i<4;i=i+1) begin:patches
            rt_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(leaf[k*16+i*4+:4]),.b(front[i*4+:4]));
        end
        for(j=0;j<4;j=j+1) begin:trunks
            rt_lane_cable #(.LENGTH_MM(TRUNK_MM)) trunk(.a(back[j*4+:4]),.b(far[k*16+j*4+:4]));
        end
    end endgenerate
endmodule
(* rt_spec="hyperscale.scope.row.v1" *)
module hs_row #(parameter RACKS=16,LEAVES=10)(inout wire [4*LEAVES*128-1:0] uplinks);
    wire [RACKS*72-1:0] endpoints;
    wire [RACKS*72-1:0] leaf_down;
    wire [LEAVES/2*1024-1:0] leaf_up;
    function integer panel_slot(input integer owner,plane);
        integer group,first,second,start;
        begin
            group=owner/2;
            first=(RACKS*18+LEAVES-1-group*2)/LEAVES;
            second=(RACKS*18+LEAVES-2-group*2)/LEAVES;
            start=4*(group*2*(RACKS*18/LEAVES)+(group*2<RACKS*18%LEAVES ? group*2 : RACKS*18%LEAVES));
            panel_slot=start+(owner%2==0 ? plane*first : 4*first+plane*second);
        end
    endfunction
    genvar r,g,p,c,l;
    generate
        for(r=0;r<RACKS;r=r+1) begin:computes
            hs_compute_rack unit(.ethernet(endpoints[r*72+:72]));
        end
        for(g=0;g<LEAVES/2;g=g+1) begin:leaves
            localparam START=4*(2*g*(RACKS*18/LEAVES)+(2*g<RACKS*18%LEAVES ? 2*g : RACKS*18%LEAVES));
            localparam COUNT=4*((RACKS*18+LEAVES-1-2*g)/LEAVES+(RACKS*18+LEAVES-2-2*g)/LEAVES);
            hs_leaf_rack #(.ENDPOINTS(RACKS*18),.OWNERS(LEAVES),.GROUP(g)) unit(
                .down(leaf_down[START+:COUNT]),.up(leaf_up[g*1024+:1024]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            for(c=0;c<RACKS*18;c=c+1) begin:computers
                localparam OWNER=c%LEAVES;
                rt_fiber #(.LENGTH_MM(15000)) trunk(
                    .a(endpoints[c*4+p]),
                    .b(leaf_down[panel_slot(OWNER,p)+c/LEAVES]));
            end
            for(l=0;l<LEAVES;l=l+1) begin:owners
                assign uplinks[(p*LEAVES+l)*128+:128]=leaf_up[(l/2)*1024+((l%2)*4+p)*128+:128];
            end
        end
    endgenerate
endmodule
// A spine hall: four spine blocks, one per plane. Its input is [compute hall][plane][quad][spine
// hall trunk][fiber]; the 4 blocks take [datacenter-wide quad][spine hall trunk][fiber].
(* rt_spec="hyperscale.scope.spine_hall.v1" *)
module hs_spine_hall #(parameter UPLINKS=29,QUADS_PER_HALL=40,HALLS=64,SPINE_HALLS=4,
    SPINES=(4/SPINE_HALLS)*UPLINKS)(inout wire [HALLS*4*QUADS_PER_HALL*SPINES*4-1:0] trunks);
    genvar p,d;
    generate for(p=0;p<4;p=p+1) begin:planes
        wire [HALLS*QUADS_PER_HALL*SPINES*4-1:0] block_trunks;
        for(d=0;d<HALLS;d=d+1) begin:halls
            assign block_trunks[d*QUADS_PER_HALL*SPINES*4+:QUADS_PER_HALL*SPINES*4]=trunks[(d*4+p)*QUADS_PER_HALL*SPINES*4+:QUADS_PER_HALL*SPINES*4];
        end
        hs_spine_block #(.PLANE_ORDINAL(p),.UPLINKS(UPLINKS),.QUADS(HALLS*QUADS_PER_HALL),.SPINE_HALLS(SPINE_HALLS)) plane(.trunks(block_trunks));
    end endgenerate
endmodule
// The spines of one plane in one spine hall: one fan-out frame per quad (datacenter-wide index Q)
// and SPINES chassis spines of 4*QUADS single-lane ports; frame Q is on ports 4Q..4Q+3 of every spine.
(* rt_spec="hyperscale.scope.plane.v1" *)
module hs_spine_block #(parameter PLANE_ORDINAL=-1,UPLINKS=29,QUADS=2560,SPINE_HALLS=4,
    SPINES=(4/SPINE_HALLS)*UPLINKS,PORTS=4*QUADS)(inout wire [QUADS*SPINES*4-1:0] trunks);
    wire [SPINES*PORTS-1:0] spine_ports;
    genvar q,t;
    generate
        for(q=0;q<QUADS;q=q+1) begin:frames
            wire [SPINES*4-1:0] out;
            hs_spine_fanout #(.UPLINKS(UPLINKS),.SPINE_HALLS(SPINE_HALLS)) frame(.trunks(trunks[q*SPINES*4+:SPINES*4]),.spines(out));
            for(t=0;t<SPINES;t=t+1) begin:ports
                assign spine_ports[t*PORTS+4*q+:4]=out[t*4+:4];
            end
        end
        for(t=0;t<SPINES;t=t+1) begin:racks
            hs_spine_rack #(.PORTS(PORTS)) unit(.ports(spine_ports[t*PORTS+:PORTS]));
        end
    endgenerate
endmodule
// The fan-out frame of ONE quad, one plane, one spine hall: a breakout cassette per inbound trunk
// (index sidx = (4/SPINE_HALLS)*u + jp) and 4 single-lane cables from its back positions, the
// cassettes in module trays of 4 (hyperscale.shuffle_tray_1u4.v1). Fiber position i of trunk sidx
// goes to spine t=(sidx + C*i) mod SPINES (output position = spine switch), at the frame's port i.
// Spine side ordered [spine t][fiber i]. One tray per rack unit of the frame's RACK_UNITS.
(* rt_spec="hyperscale.fanout_frame.v1" *)
module hs_spine_fanout #(parameter UPLINKS=29,SPINE_HALLS=4,CABLE_MM=15000,RACK_UNITS=48,
    SPINES=(4/SPINE_HALLS)*UPLINKS,
    C=(SPINES/4>1 ? SPINES/4 : 1),
    TRAYS=(SPINES+3)/4)(inout wire [SPINES*4-1:0] trunks,inout wire [SPINES*4-1:0] spines);
    genvar t,k,i;
    generate
        if(TRAYS>RACK_UNITS) begin:too_many_trays
            rt_error_hs_fanout_frame_trays_exceed_the_rack_height guard();
        end
        for(t=0;t<TRAYS;t=t+1) begin:trays
            localparam POPULATED=(SPINES-4*t<4 ? SPINES-4*t : 4);
            wire [POPULATED*4-1:0] out;
            hs_cassette_tray #(.POPULATED(POPULATED),.CABLE_MM(CABLE_MM)) tray(.trunks(trunks[t*16+:POPULATED*4]),.drops(out));
            for(k=0;k<POPULATED;k=k+1) begin:cassettes
                for(i=0;i<4;i=i+1) begin:fibers
                    assign spines[((4*t+k+C*i)%SPINES)*4+i]=out[k*4+i];
                end
            end
        end
    endgenerate
endmodule
// A cassette tray: POPULATED (at most the tray's 4 positions) breakout cassettes side by side, each
// with a single-lane cable from its four back positions. Drop k*4+i is fibre i of the cassette at
// position k; the frame joins the drops to its spine ports.
(* rt_spec="hyperscale.shuffle_tray_1u4.v1" *)
module hs_cassette_tray #(parameter POPULATED=4,CABLE_MM=15000)(inout wire [POPULATED*4-1:0] trunks,inout wire [POPULATED*4-1:0] drops);
    genvar k,i;
    generate for(k=0;k<POPULATED;k=k+1) begin:slots
        wire [3:0] lanes;
        hs_cassette cassette(.front(trunks[k*4+:4]),.back(lanes));
        for(i=0;i<4;i=i+1) begin:fibers
            rt_duplex #(.LENGTH_MM(CABLE_MM)) cable(.a(lanes[i]),.b(drops[k*4+i]));
        end
    end endgenerate
endmodule
