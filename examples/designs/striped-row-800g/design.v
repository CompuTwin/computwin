// A striped row pair (RT-ARCH-814 decision 35, step 4b.3i-vocab). Node rack r, node n, NIC k,
// breakout b, lane y: trunk position p = 2k+b; patch group g = p; panel j = r div 2; rear position
// q = NODES*(r mod 2)+n; shuffle module m = q div 4, in face i = q mod 4; out face o = (i+y) mod 4;
// plane P = 4p+o; leaf rack p div 2, leaf o of group p; leaf down face (NODES/2)*j+m, lane i.
// Every leaf is one plane, up faces = down faces. Row end: per row pair and plane one two-face
// shuffle part per up face t; in face i is up face t of the leaf of row 2w+i; out face o (lane y of
// in face i leaves on o = (i+y) mod 2) is trunk T = 2t+o, to spine hall T mod SPINE_HALLS. Spine side: a one-pair patch frame per spine, trunk position =
// spine face. All sizes follow the parameters of sr_site: a leaf has D down and D up faces (two to
// a cage, down faces first, so with D odd one cage holds the last down face and the first up face),
// a spine has ceil(PAIRS/2) cages, a node has NICS cages; their specifications generate exactly
// that many ports.

// A trunk: one connector per node (a 4-lane cable), all in one module, so one failure unit.
module sr_trunk #(parameter NODES=4, LENGTH_MM=20000)(inout wire [NODES*4-1:0] near,far);
    genvar n;
    generate for(n=0;n<NODES;n=n+1) begin:cables
        sr_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[n*4+:4]));
    end endgenerate
endmodule

// A node rack: NODES nodes of four NICs and TRUNKS = 2*NICS vertical trunks; trunk p takes face p of
// every node. The rack is a transparent container; far[(p*NODES+n)*4+:4] is trunk p, node n.
(* rt_spec="striped-row.rack.v1" *)
module sr_node_rack #(parameter NODES=4, NICS=1, LENGTH_MM=20000)(inout wire [2*NICS*NODES*4-1:0] far);
    wire [NODES*NICS*8-1:0] nics;
    genvar n,p,k;
    generate
        for(n=0;n<NODES;n=n+1) begin:nodes
            sr_computer #(.NICS(NICS)) node(.p(nics[n*NICS*8+:NICS*8]));
        end
        for(p=0;p<2*NICS;p=p+1) begin:trunks
            wire [NODES*4-1:0] near;
            for(n=0;n<NODES;n=n+1) begin:taps
                assign near[n*4+:4]=nics[n*NICS*8+p*4+:4];
            end
            sr_trunk #(.NODES(NODES),.LENGTH_MM(LENGTH_MM)) trunk(.near(near),.far(far[p*NODES*4+:NODES*4]));
        end
    endgenerate
endmodule

// A patch panel: a tray of the SKU striped-row.tray-2u9.v1 holding MODS shuffle modules. Rear
// position q is the front face q mod 4 of module q div 4 (the trunk cable's own end); out face o of
// module m leaves on a patch cable to down[(o*MODS+m)*4+:4].
(* rt_spec="striped-row.tray-2u9.v1" *)
module sr_panel_tray #(parameter MODS=2, PATCH_MM=2000)(inout wire [MODS*16-1:0] rear,down);
    if(MODS>9) begin:overfull
        rt_error_striped_row_panel_tray_holds_at_most_9_modules fail();
    end
    genvar m,o;
    generate for(m=0;m<MODS;m=m+1) begin:slots
        wire [15:0] back;
        sr_shuffle part(.front(rear[m*16+:16]),.back(back));
        for(o=0;o<4;o=o+1) begin:legs
            sr_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(back[o*4+:4]),.b(down[(o*MODS+m)*4+:4]));
        end
    end endgenerate
endmodule

// A patch group of a leaf rack: the panels of the group (one per two node racks) and its four leaves.
// rear[(r*NODES+n)*4+:4] is the trunk connector of node n of rack r; up[(o*U+f)*4+:4] is up face f of
// leaf o.
module sr_group #(parameter RACKS=2, NODES=4, U=2, PATCH_MM=2000)(inout wire [RACKS*NODES*4-1:0] rear,inout wire [4*U*4-1:0] up);
    localparam MODS=NODES/2;
    localparam PAIRS=RACKS/2;
    localparam D=PAIRS*MODS;
    wire [4*D*4-1:0] legs;
    genvar j,o,m;
    generate
        for(j=0;j<PAIRS;j=j+1) begin:panels
            wire [MODS*16-1:0] down;
            sr_panel_tray #(.MODS(MODS),.PATCH_MM(PATCH_MM)) tray(.rear(rear[j*2*NODES*4+:2*NODES*4]),.down(down));
            for(o=0;o<4;o=o+1) begin:faces
                for(m=0;m<MODS;m=m+1) begin:modules
                    assign legs[(o*D+MODS*j+m)*4+:4]=down[(o*MODS+m)*4+:4];
                end
            end
        end
        for(o=0;o<4;o=o+1) begin:leaves
            wire [D*4-1:0] dn;
            wire [U*4-1:0] upl;
            assign dn=legs[o*D*4+:D*4];
            assign up[o*U*4+:U*4]=upl;
            sr_leaf #(.DOWN_FACES(D),.UP_FACES(U)) leaf(.down(dn),.up(upl));
        end
    endgenerate
endmodule

// A leaf rack: two patch groups (trunk positions 2k and 2k+1 of every node rack of the row).
(* rt_spec="striped-row.rack.v1" *)
module sr_leaf_rack #(parameter RACKS=2, NODES=4, U=2, PATCH_MM=2000)(inout wire [2*RACKS*NODES*4-1:0] rear,inout wire [8*U*4-1:0] up);
    genvar g;
    generate for(g=0;g<2;g=g+1) begin:groups
        sr_group #(.RACKS(RACKS),.NODES(NODES),.U(U),.PATCH_MM(PATCH_MM)) group(.rear(rear[g*RACKS*NODES*4+:RACKS*NODES*4]),.up(up[g*4*U*4+:4*U*4]));
    end endgenerate
endmodule

// A row: RACKS node racks and NICS leaf racks. rear[((p*RACKS+r)*NODES+n)*4+:4]: trunk p of node rack
// r, node n. up[(P*U+f)*4+:4]: up face f of the leaf of plane P.
module sr_row #(parameter RACKS=2, NODES=4, NICS=1, U=2, TRUNK_MM=20000, PATCH_MM=2000)(inout wire [8*NICS*U*4-1:0] up);
    wire [2*NICS*RACKS*NODES*4-1:0] rear;
    genvar r,p,n,k;
    generate
        for(r=0;r<RACKS;r=r+1) begin:node_racks
            wire [2*NICS*NODES*4-1:0] far;
            sr_node_rack #(.NODES(NODES),.NICS(NICS),.LENGTH_MM(TRUNK_MM)) rack(.far(far));
            for(p=0;p<2*NICS;p=p+1) begin:positions
                for(n=0;n<NODES;n=n+1) begin:connectors
                    assign rear[((p*RACKS+r)*NODES+n)*4+:4]=far[(p*NODES+n)*4+:4];
                end
            end
        end
        for(k=0;k<NICS;k=k+1) begin:leaf_racks
            sr_leaf_rack #(.RACKS(RACKS),.NODES(NODES),.U(U),.PATCH_MM(PATCH_MM)) rack(
                .rear(rear[2*k*RACKS*NODES*4+:2*RACKS*NODES*4]),.up(up[8*k*U*4+:8*U*4]));
        end
    endgenerate
endmodule

// A row-end tray of the SKU striped-row.tray-1u8.v1: POPULATED two-face shuffle parts side by side,
// slot s holding one part; per part a 4-lane patch cable from each of its two in faces and a 4-lane
// trunk on each of its two out faces.
(* rt_spec="striped-row.tray-1u8.v1" *)
module sr_eor_tray #(parameter POPULATED=8, PATCH_MM=2000, TRUNK_MM=100000)(inout wire [POPULATED*8-1:0] leaf,far);
    if(POPULATED>8) begin:overfull
        rt_error_striped_row_row_end_tray_holds_at_most_8_parts fail();
    end
    genvar s,i,o;
    generate for(s=0;s<POPULATED;s=s+1) begin:slots
        wire [7:0] front,back;
        sr_shuffle2 part(.front(front),.back(back));
        for(i=0;i<2;i=i+1) begin:patches
            sr_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(leaf[s*8+i*4+:4]),.b(front[i*4+:4]));
        end
        for(o=0;o<2;o=o+1) begin:trunks
            sr_lane_cable #(.LENGTH_MM(TRUNK_MM)) trunk(.a(back[o*4+:4]),.b(far[s*8+o*4+:4]));
        end
    end endgenerate
endmodule

// The row-end rack of one row pair: per plane P and uplink face t < U one part; idx = P*U+t sits in
// tray idx div 8, slot idx mod 8. In face i of the part is up face t of the leaf of plane P in row i
// of the pair: leaf[((i*PLANES+P)*U+t)*4+:4]. far[(idx*2+o)*4+:4] is trunk T = 2t+o of plane P.
(* rt_spec="striped-row.rack.v1" *)
module sr_eor_rack #(parameter PLANES=8, U=3, PATCH_MM=2000, TRUNK_MM=100000)(inout wire [2*PLANES*U*4-1:0] leaf,inout wire [PLANES*U*8-1:0] far);
    localparam PARTS=PLANES*U;
    localparam TRAYS=(PARTS+7)/8;
    genvar x,s,i;
    generate for(x=0;x<TRAYS;x=x+1) begin:trays
        localparam POP=(PARTS-8*x)<8 ? (PARTS-8*x) : 8;
        wire [POP*8-1:0] lf;
        for(s=0;s<POP;s=s+1) begin:slots
            for(i=0;i<2;i=i+1) begin:faces
                assign lf[s*8+i*4+:4]=leaf[((i*PLANES+(8*x+s)/U)*U+(8*x+s)%U)*4+:4];
            end
        end
        sr_eor_tray #(.POPULATED(POP),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM)) tray(.leaf(lf),.far(far[x*64+:POP*8]));
    end endgenerate
endmodule

// The spine rack of one plane in one spine hall: S spines, spine s with a frame whose front face w
// is the trunk of row pair w and whose back face w patches to spine face w:
// trunk[(w*S+s)*4+:4].
(* rt_spec="striped-row.rack.v1" *)
module sr_spine_rack #(parameter PAIRS=1, S=1, PATCH_MM=3000)(inout wire [PAIRS*S*4-1:0] trunk);
    genvar s,w;
    generate for(s=0;s<S;s=s+1) begin:spines
        localparam SPORTS=(PAIRS+1)/2;
        wire [7:0] fr,bk;
        wire [SPORTS*8-1:0] sp;
        for(w=0;w<PAIRS;w=w+1) begin:faces
            assign fr[w*4+:4]=trunk[(w*S+s)*4+:4];
            sr_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(bk[w*4+:4]),.b(sp[w*4+:4]));
        end
        sr_frame frame(.front(fr),.back(bk));
        sr_spine #(.PORTS(SPORTS)) spine(.p(sp));
    end endgenerate
endmodule

// A spine hall: one spine rack per plane. trunk[(P*PAIRS*S+w*S+s)*4+:4].
module sr_spine_hall #(parameter PLANES=8, PAIRS=1, S=1, PATCH_MM=3000)(inout wire [PLANES*PAIRS*S*4-1:0] trunk);
    genvar P;
    generate for(P=0;P<PLANES;P=P+1) begin:planes
        sr_spine_rack #(.PAIRS(PAIRS),.S(S),.PATCH_MM(PATCH_MM)) rack(.trunk(trunk[P*PAIRS*S*4+:PAIRS*S*4]));
    end endgenerate
endmodule

module sr_site;
    localparam ROWS=2;          // rows, even, 2 or 4 (a spine has two faces: one per row pair)
    localparam RACKS=2;         // node racks per row, even (two on each patch panel)
    localparam NODES=6;         // nodes per rack, even (positions per panel 2*NODES a multiple of 4)
    localparam NICS=1;          // 800G NICs per node, 1 to 4
    localparam SPINE_HALLS=4;   // 2 or 4
    localparam NODE_TRUNK_MM=20000;
    localparam PANEL_PATCH_MM=2000;
    localparam EOR_PATCH_MM=2000;
    localparam EOR_TRUNK_MM=100000;
    localparam FRAME_PATCH_MM=3000;
    localparam TRUNKS=2*NICS;
    localparam PLANES=4*TRUNKS;
    localparam MODS=NODES/2;
    localparam D=(RACKS/2)*MODS;      // down faces per leaf: one lane of every node of the row each
    localparam U=D;                   // up faces per leaf: exactly 1:1, odd when D is odd
    localparam PAIRS=ROWS/2;
    localparam TR=2*U;                // trunks per row pair and plane: T = 2t+o
    localparam SQ=TR/SPINE_HALLS;     // spine hall h holds SQ + (h < TR mod SPINE_HALLS) spines per plane
    localparam SR=TR%SPINE_HALLS;
    if(RACKS%2!=0 || RACKS<2) begin:racks_even
        rt_error_striped_row_racks_per_row_must_be_even fail();
    end
    if((2*NODES)%4!=0) begin:positions
        rt_error_striped_row_positions_per_panel_must_be_a_multiple_of_4 fail();
    end
    if(NICS<1 || NICS>4) begin:nics
        rt_error_striped_row_nics_must_be_1_to_4 fail();
    end
    if(ROWS!=2 && ROWS!=4) begin:rows_guard
        rt_error_striped_row_rows_must_be_2_or_4 fail();
    end
    if(SPINE_HALLS!=2 && SPINE_HALLS!=4) begin:halls_guard
        rt_error_striped_row_spine_halls_must_be_2_or_4 fail();
    end
    wire [ROWS*PLANES*U*4-1:0] leaf_up;
    wire [PAIRS*PLANES*U*8-1:0] eor_far;
    wire [TR*PLANES*PAIRS*4-1:0] hall_in;
    genvar w,rw,P,T,h;
    generate
        for(rw=0;rw<ROWS;rw=rw+1) begin:rows
            sr_row #(.RACKS(RACKS),.NODES(NODES),.NICS(NICS),.U(U),.TRUNK_MM(NODE_TRUNK_MM),.PATCH_MM(PANEL_PATCH_MM)) row(.up(leaf_up[rw*PLANES*U*4+:PLANES*U*4]));
        end
        for(w=0;w<PAIRS;w=w+1) begin:pairs
            wire [2*PLANES*U*4-1:0] lf;
            assign lf=leaf_up[w*2*PLANES*U*4+:2*PLANES*U*4];
            sr_eor_rack #(.PLANES(PLANES),.U(U),.PATCH_MM(EOR_PATCH_MM),.TRUNK_MM(EOR_TRUNK_MM)) eor(.leaf(lf),.far(eor_far[w*PLANES*U*8+:PLANES*U*8]));
            for(P=0;P<PLANES;P=P+1) begin:planes
                for(T=0;T<TR;T=T+1) begin:trunks
                    assign hall_in[(((T%SPINE_HALLS)*SQ+((T%SPINE_HALLS)<SR ? (T%SPINE_HALLS) : SR))*PLANES*PAIRS+(P*PAIRS+w)*(SQ+((T%SPINE_HALLS)<SR ? 1 : 0))+T/SPINE_HALLS)*4+:4]=eor_far[w*PLANES*U*8+(P*TR+T)*4+:4];
                end
            end
        end
        for(h=0;h<SPINE_HALLS;h=h+1) begin:halls
            localparam SH=SQ+(h<SR ? 1 : 0);
            sr_spine_hall #(.PLANES(PLANES),.PAIRS(PAIRS),.S(SH),.PATCH_MM(FRAME_PATCH_MM)) hall(.trunk(hall_in[(h*SQ+(h<SR ? h : SR))*PLANES*PAIRS*4+:PLANES*PAIRS*SH*4]));
        end
    endgenerate
endmodule

module design;
    sr_site site();
endmodule
