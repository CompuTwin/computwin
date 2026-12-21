// A shuffle tray (the manufactured configuration lane-shuffle-800g.tray-1u4.v1: 1U, 4 module
// positions): POPULATED end-of-row 8 x 8 shuffle parts side by side, slot u holding the part of
// uplink index u. Per part an 8-lane patch cable from each of the eight leaves to its front face
// and an 8-lane trunk on each back face. Lane y of front face l leaves on back face j=(l+y)%8 at
// position l.
(* rt_spec="lane-shuffle-800g.tray-1u4.v1" *)
module ls8_shuffle_tray #(parameter POPULATED=2)(inout wire [POPULATED*64-1:0] leaf,inout wire [POPULATED*64-1:0] far);
    genvar u,l,j;
    generate for(u=0;u<POPULATED;u=u+1) begin:slots
        wire [63:0] front,back;
        ls8_shuffle part(.front(front),.back(back));
        for(l=0;l<8;l=l+1) begin:patches
            ls8_lane_cable #(.LENGTH_MM(15000)) patch(.a(leaf[u*64+l*8+:8]),.b(front[l*8+:8]));
        end
        for(j=0;j<8;j=j+1) begin:trunks
            ls8_lane_cable #(.LENGTH_MM(200000)) trunk(.a(back[j*8+:8]),.b(far[u*64+j*8+:8]));
        end
    end endgenerate
endmodule
// One plane of one octet: eight leaves, each with two 800G downlinks (a computer on each) and two
// uplink ports of eight 100G lanes. Stage 1 (end of row): one 64-lane shuffle part per uplink
// index; the parts sit in one shuffle tray. Stage 2 (spine halls): trunk t of uplink u goes to
// spine hall t%2 and lands whole on the port of spine 4u+t/2 of that hall, through the hall's
// patch frame (frame position = spine) and a 15 m patch. The plane is the rack: the tray and the
// two frames stand from U1 (constraints.tcl).
(* rt_spec="lane-shuffle-800g.rack.v1" *)
module ls8_plane;
    localparam LEAVES=8, UPLINKS=2, HALLS=2;
    localparam SPINES=4*UPLINKS;            // per hall
    wire [LEAVES*16-1:0] leaf_up;
    wire [UPLINKS*64-1:0] leaf_side,far_side;
    wire [HALLS*SPINES*8-1:0] spine_ports;
    genvar l,d,u,t,h,s,k;
    generate
        for(l=0;l<LEAVES;l=l+1) begin:leaves
            wire [1:0] down;
            ls8_leaf leaf(.down(down),.up(leaf_up[l*16+:16]));
            for(d=0;d<2;d=d+1) begin:hosts
                wire nic;
                ls8_computer node(.nic(nic));
                ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));
            end
        end
        for(u=0;u<UPLINKS;u=u+1) begin:ports
            for(l=0;l<LEAVES;l=l+1) begin:faces
                assign leaf_side[u*64+l*8+:8]=leaf_up[l*16+u*8+:8];
            end
        end
        ls8_shuffle_tray #(.POPULATED(UPLINKS)) eor(.leaf(leaf_side),.far(far_side));
        for(h=0;h<HALLS;h=h+1) begin:frames
            wire [63:0] front,back;
            ls8_frame frame(.front(front),.back(back));
            // Frame position k holds the trunk of uplink k/4 whose index t has t%2==h and
            // t/2==k%4; its back position k goes by a patch to spine k of the hall.
            for(k=0;k<SPINES;k=k+1) begin:positions
                assign front[k*8+:8]=far_side[(k/4)*64+(2*(k%4)+h)*8+:8];
                ls8_lane_cable #(.LENGTH_MM(15000)) patch(.a(back[k*8+:8]),.b(spine_ports[(h*SPINES+k)*8+:8]));
            end
        end
        for(h=0;h<HALLS;h=h+1) begin:halls
            for(s=0;s<SPINES;s=s+1) begin:spines
                ls8_spine spine(.p(spine_ports[(h*SPINES+s)*8+:8]));
            end
        end
    endgenerate
endmodule

module design;
    ls8_plane plane();
endmodule
