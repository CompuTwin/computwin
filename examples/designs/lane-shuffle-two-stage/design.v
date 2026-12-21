// A shuffle tray (the manufactured configuration lane-shuffle.tray-1u4.v1: 1U, 4 module positions):
// POPULATED end-of-row shuffle parts side by side, slot u holding the part of uplink index u. Per
// part a 4-lane patch cable from each of the four leaves to its front face and a 4-lane trunk on
// each back face. Lane y of front face l leaves on back face j=(l+y)%4 at position l.
(* rt_spec="lane-shuffle.tray-1u4.v1" *)
module ls_shuffle_tray #(parameter POPULATED=2)(inout wire [POPULATED*16-1:0] leaf,inout wire [POPULATED*16-1:0] far);
    genvar u,l,j;
    generate for(u=0;u<POPULATED;u=u+1) begin:slots
        wire [15:0] front,back;
        ls_shuffle part(.front(front),.back(back));
        for(l=0;l<4;l=l+1) begin:patches
            ls_lane_cable #(.LENGTH_MM(2000)) patch(.a(leaf[u*16+l*4+:4]),.b(front[l*4+:4]));
        end
        for(j=0;j<4;j=j+1) begin:trunks
            ls_lane_cable #(.LENGTH_MM(400000)) trunk(.a(back[j*4+:4]),.b(far[u*16+j*4+:4]));
        end
    end endgenerate
endmodule
// A cassette tray of the same SKU: POPULATED breakout cassettes side by side, each with four
// single-lane duplex cables from its back positions. Drop k*4+i is lane i of the cassette in slot k.
(* rt_spec="lane-shuffle.tray-1u4.v1" *)
module ls_cassette_tray #(parameter POPULATED=4)(inout wire [POPULATED*4-1:0] trunks,inout wire [POPULATED*4-1:0] drops);
    genvar k,i;
    generate for(k=0;k<POPULATED;k=k+1) begin:slots
        wire [3:0] lanes;
        ls_cassette cassette(.front(trunks[k*4+:4]),.back(lanes));
        for(i=0;i<4;i=i+1) begin:fibers
            ls_duplex #(.LENGTH_MM(5000)) cable(.a(lanes[i]),.b(drops[k*4+i]));
        end
    end endgenerate
endmodule
// One plane, two rows of two leaves (one quad). Every leaf has two uplink ports of four 100G
// lanes. Stage 1 (end of row): one 16-lane shuffle part per uplink index spreads a port's four
// lanes over four trunks; the parts sit in one shuffle tray. Stage 2 (spine halls): each trunk ends
// on a breakout cassette whose four single lanes go by duplex cables to four different spines of
// the hall; the four cassettes of one part's trunks sit in one cassette tray. The plane is the
// rack: its trays stand from U1 (constraints.tcl).
(* rt_spec="lane-shuffle.rack.v1" *)
module ls_plane;
    localparam LEAVES=4, UPLINKS=2, HALLS=2;
    localparam TRUNKS=4;                    // per end-of-row part
    localparam SPINES=2*UPLINKS;            // per hall
    localparam C=(2*UPLINKS)/4>1 ? (2*UPLINKS)/4 : 1;
    localparam SPINE_PORTS=LEAVES;          // one single-lane port per leaf of the plane
    wire [LEAVES*8-1:0] leaf_up;
    wire [UPLINKS*16-1:0] leaf_side,far_side;
    wire [HALLS*SPINES*SPINE_PORTS-1:0] spine_ports;
    genvar l,d,u,j,h,s,k;
    generate
        for(l=0;l<LEAVES;l=l+1) begin:leaves
            wire [1:0] down;
            ls_leaf leaf(.down(down),.up(leaf_up[l*8+:8]));
            for(d=0;d<2;d=d+1) begin:hosts
                wire nic;
                ls_computer node(.nic(nic));
                ls_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));
            end
        end
        for(u=0;u<UPLINKS;u=u+1) begin:ports
            for(l=0;l<LEAVES;l=l+1) begin:faces
                assign leaf_side[u*16+l*4+:4]=leaf_up[l*8+u*4+:4];
            end
        end
        ls_shuffle_tray #(.POPULATED(UPLINKS)) eor(.leaf(leaf_side),.far(far_side));
        for(u=0;u<UPLINKS;u=u+1) begin:cassettes
            wire [TRUNKS*4-1:0] out;
            ls_cassette_tray #(.POPULATED(TRUNKS)) tray(.trunks(far_side[u*16+:TRUNKS*4]),.drops(out));
            for(j=0;j<TRUNKS;j=j+1) begin:trunks
                // Trunk j goes to spine hall j%2; its cassette lane k lands on spine
                // (2u + j/2 + C*k) mod SPINES of that hall, at single-lane port k.
                for(k=0;k<4;k=k+1) begin:drops
                    assign spine_ports[((j%2)*SPINES+(2*u+j/2+C*k)%SPINES)*SPINE_PORTS+k]=out[j*4+k];
                end
            end
        end
        for(h=0;h<HALLS;h=h+1) begin:halls
            for(s=0;s<SPINES;s=s+1) begin:spines
                ls_spine #(.PORTS(SPINE_PORTS)) spine(.p(spine_ports[(h*SPINES+s)*SPINE_PORTS+:SPINE_PORTS]));
            end
        end
    endgenerate
endmodule

module design;
    ls_plane plane();
endmodule
