// The 2 GW stress fixture: the owner's striped-row datacenter (RT-ARCH-814 decisions 35 to 38, step
// 4b.3i). Full authored defaults; reduced tests override only population parameters. README.md has
// the arithmetic, the closed forms and the plans.
//
// Node rack r, node n (0..17), NIC k, breakout b, lane y: trunk position p = 2k+b (8 per node rack,
// each trunk one 4-lane connector per node, 18 of them). Patch group g = p of the row; panel
// j = r div 2 (a 2U tray of 9 shuffle modules, two node racks per panel); rear position
// q = 18 (r mod 2) + n; module m = q div 4, in face i = q mod 4; out face o = (i+y) mod 4 goes to
// switch o of the group, so the plane is P = 4p+o and every leaf is one plane. A leaf has D = RACKS
// 9 / 2 down faces (one lane from every node of the row each: leaf down face 9 j + m, lane i) and
// D up faces. At the row end one two-face part per row pair, plane and up face t takes up face t of
// the leaf of row 2w (in face 0) and row 2w+1 (in face 1); lane y of in face i leaves on out face
// (i+y) mod 2 at position 2i + y div 2; out face o is trunk T = 2t+o of the pair and plane, to spine
// hall T mod SPINE_HALLS as its class T div SPINE_HALLS. In a spine hall a class of a plane is one
// spine per match of the round (class mod (C-1)) of the circle-method round robin over the plane's
// C cells of CELL row pairs, a spine face being 64 slot + e for the pair at offset e of the cell in
// slot (or all the plane's row pairs on one spine when the plane fits one). A trunk lands whole on
// one face of a 64-port 800G spine through a patch frame.
module design #(parameter HALLS=192, FLOORS=12, SPINE_HALLS=4, ROWS_PER_HALL=8, RACKS_PER_ROW=10, FLOOR_SCOPE=0, SPINE_FACES=128);
    hs_datacenter #(.HALLS(HALLS),.FLOORS(FLOORS),.SPINE_HALLS(SPINE_HALLS),.ROWS(ROWS_PER_HALL),.RACKS(RACKS_PER_ROW),.FLOOR_SCOPE(FLOOR_SCOPE),.SPINE_FACES(SPINE_FACES)) DC();
endmodule

// HALLS compute halls on FLOORS floors and SPINE_HALLS spine halls stacked in the core on the
// centre floors. The trunk ends of every compute hall are joined to the spine halls in the layout
// of a spine hall's input: [plane][class][row pair of the datacenter].
(* rt_spec="hyperscale.scope.datacenter.v1" *)
module hs_datacenter #(parameter HALLS=192,FLOORS=12,SPINE_HALLS=4,ROWS=8,RACKS=10,FLOOR_SCOPE=0,SPINE_FACES=128,
    D=RACKS*9/2,                    // down faces and up faces of a leaf
    HP=ROWS/2,                      // row pairs of a hall
    TR=2*D,                         // trunks per row pair and plane
    SQ=TR/SPINE_HALLS,              // classes of spine hall h: SQ + (h < SR)
    SR=TR%SPINE_HALLS,
    PAIRS=HALLS*HP,                 // row pairs of a plane
    CELL=SPINE_FACES/2,
    HPF=HALLS/FLOORS);
    genvar f,h,d,s,H,P,c;
    generate
        if(RACKS<2 || RACKS>14 || RACKS%2!=0) begin:bad_racks
            rt_error_hs_racks_per_row_must_be_even_from_2_to_14 guard();
        end
        if(ROWS<2 || ROWS%2!=0) begin:bad_rows
            rt_error_hs_rows_per_hall_must_be_even guard();
        end
        if(SPINE_HALLS!=1 && SPINE_HALLS!=2 && SPINE_HALLS!=4) begin:bad_spine_halls
            rt_error_hs_spine_halls_must_be_1_2_or_4_to_divide_the_four_lanes_of_a_face guard();
        end
        if(SPINE_HALLS>FLOORS) begin:spine_halls_exceed_floors
            rt_error_hs_spine_halls_must_not_exceed_floors guard();
        end
        if(HALLS%FLOORS!=0) begin:bad_halls
            rt_error_hs_halls_must_divide_over_floors guard();
        end
        if((FLOORS>1 || FLOOR_SCOPE ? HALLS/FLOORS : HALLS)>16) begin:too_many_halls
            rt_error_hs_at_most_16_halls_per_floor_around_the_core guard();
        end
        if(SPINE_FACES!=4 && SPINE_FACES!=8 && SPINE_FACES!=16 && SPINE_FACES!=32 && SPINE_FACES!=64 && SPINE_FACES!=128) begin:bad_faces
            rt_error_hs_spine_faces_must_be_an_enumerated_frame_size_4_to_128 guard();
        end
        if(PAIRS>2*CELL && PAIRS%(2*CELL)!=0) begin:bad_cover
            rt_error_hs_halls_must_be_a_multiple_of_32_or_the_plane_must_fit_one_spine guard();
        end
    endgenerate
    // The input of spine hall h: [plane][class][row pair], at 4-bit offset 32 PAIRS (h SQ + min(h, SR)).
    wire [32*PAIRS*TR*4-1:0] trunks;
    generate
        if(FLOORS>1 || FLOOR_SCOPE) begin:multi_floor
            for(f=0;f<FLOORS;f=f+1) begin:floors
                wire [HPF*32*HP*TR*4-1:0] far;
                hs_floor #(.HALLS(HPF),.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(SPINE_HALLS)) level(.trunks(far));
                for(h=0;h<SPINE_HALLS;h=h+1) begin:spine_halls
                    localparam CH=SQ+(h<SR ? 1 : 0);
                    localparam HB=32*(h*SQ+(h<SR ? h : SR));
                    for(P=0;P<32;P=P+1) begin:planes
                        for(c=0;c<CH;c=c+1) begin:classes
                            assign trunks[(PAIRS*HB+(P*CH+c)*PAIRS+f*HPF*HP)*4+:HPF*HP*4]=far[(HPF*HP*HB+(P*CH+c)*HPF*HP)*4+:HPF*HP*4];
                        end
                    end
                end
            end
        end else begin:single_floor
            for(H=0;H<HALLS;H=H+1) begin:halls
                wire [32*HP*TR*4-1:0] far;
                hs_hall #(.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(SPINE_HALLS)) hall(.trunks(far));
                for(h=0;h<SPINE_HALLS;h=h+1) begin:spine_halls
                    localparam CH=SQ+(h<SR ? 1 : 0);
                    localparam HB=32*(h*SQ+(h<SR ? h : SR));
                    for(P=0;P<32;P=P+1) begin:planes
                        for(c=0;c<CH;c=c+1) begin:classes
                            assign trunks[(PAIRS*HB+(P*CH+c)*PAIRS+H*HP)*4+:HP*4]=far[(HP*HB+(P*CH+c)*HP)*4+:HP*4];
                        end
                    end
                end
            end
        end
        for(s=0;s<SPINE_HALLS;s=s+1) begin:spine_halls
            localparam CH=SQ+(s<SR ? 1 : 0);
            hs_spine_hall #(.CH(CH),.PAIRS(PAIRS),.CELL(CELL)) hall(.trunk(trunks[32*PAIRS*(s*SQ+(s<SR ? s : SR))*4+:32*CH*PAIRS*4]));
        end
    endgenerate
endmodule

// A floor: HALLS compute halls. Its far ends are in the layout [spine hall][plane][class][hall][row
// pair of the hall], so that the row pairs of the floor are contiguous per plane and class.
(* rt_spec="hyperscale.scope.floor.v1" *)
module hs_floor #(parameter HALLS=16,ROWS=8,RACKS=10,SPINE_HALLS=4,
    D=RACKS*9/2,HP=ROWS/2,TR=2*D,SQ=TR/SPINE_HALLS,SR=TR%SPINE_HALLS)(inout wire [HALLS*32*HP*TR*4-1:0] trunks);
    genvar hh,h,P,c;
    generate
        if(HALLS>16) begin:too_many_halls
            rt_error_hs_at_most_16_halls_per_floor_around_the_core guard();
        end
        for(hh=0;hh<HALLS;hh=hh+1) begin:halls
            wire [32*HP*TR*4-1:0] far;
            hs_hall #(.ROWS(ROWS),.RACKS(RACKS),.SPINE_HALLS(SPINE_HALLS)) hall(.trunks(far));
            for(h=0;h<SPINE_HALLS;h=h+1) begin:spine_halls
                localparam CH=SQ+(h<SR ? 1 : 0);
                localparam HB=32*(h*SQ+(h<SR ? h : SR));
                for(P=0;P<32;P=P+1) begin:planes
                    for(c=0;c<CH;c=c+1) begin:classes
                        assign trunks[(HALLS*HP*HB+(P*CH+c)*HALLS*HP+hh*HP)*4+:HP*4]=far[(HP*HB+(P*CH+c)*HP)*4+:HP*4];
                    end
                end
            end
        end
    endgenerate
endmodule

// One compute hall: ROWS rows (even), and per row pair and group of PL planes one row-end shuffle
// rack. Its far ends are [spine hall][plane][class][row pair of the hall]; trunk T of plane P of
// row pair q is class T div SPINE_HALLS of spine hall T mod SPINE_HALLS. PL planes per rack: 8 (so
// 4 racks per row pair and one 1U tray per up face), 4 when a leaf has more than 48 up faces.
(* rt_spec="hyperscale.scope.hall.v1" *)
module hs_hall #(parameter ROWS=8,RACKS=10,SPINE_HALLS=4,
    D=RACKS*9/2,HP=ROWS/2,PL=(D<=48 ? 8 : 4),ER=32/PL,TR=2*D,SQ=TR/SPINE_HALLS,SR=TR%SPINE_HALLS)(inout wire [32*HP*TR*4-1:0] trunks);
    wire [ROWS*32*D*4-1:0] leaf_up;
    genvar rw,q,e,i,Pl,T;
    generate
        if(RACKS<2 || RACKS>14 || RACKS%2!=0) begin:bad_racks
            rt_error_hs_racks_per_row_must_be_even_from_2_to_14 guard();
        end
        if(ROWS<2 || ROWS%2!=0) begin:bad_rows
            rt_error_hs_rows_per_hall_must_be_even guard();
        end
        for(rw=0;rw<ROWS;rw=rw+1) begin:rows
            hs_row #(.RACKS(RACKS)) row(.up(leaf_up[rw*32*D*4+:32*D*4]));
        end
        for(q=0;q<HP;q=q+1) begin:pairs
            for(e=0;e<ER;e=e+1) begin:racks
                wire [2*PL*D*4-1:0] lf;
                wire [PL*D*8-1:0] far;
                hs_eor_rack #(.PL(PL),.D(D)) rack(.leaf(lf),.far(far));
                for(i=0;i<2;i=i+1) begin:faces
                    assign lf[i*PL*D*4+:PL*D*4]=leaf_up[((2*q+i)*32*D+PL*e*D)*4+:PL*D*4];
                end
                for(Pl=0;Pl<PL;Pl=Pl+1) begin:planes
                    for(T=0;T<TR;T=T+1) begin:trunk_ends
                        assign trunks[(32*(((T%SPINE_HALLS)*SQ+((T%SPINE_HALLS)<SR ? (T%SPINE_HALLS) : SR))*HP)+((PL*e+Pl)*(SQ+((T%SPINE_HALLS)<SR ? 1 : 0))+T/SPINE_HALLS)*HP+q)*4+:4]=far[(Pl*TR+T)*4+:4];
                    end
                end
            end
        end
    endgenerate
endmodule

// A row: RACKS node racks and 4 leaf racks. up[(P*D+t)*4+:4] is up face t of the leaf of plane P.
(* rt_spec="hyperscale.scope.row.v1" *)
module hs_row #(parameter RACKS=10,TRUNK_MM=15000,PATCH_MM=1500,D=RACKS*9/2)(inout wire [32*D*4-1:0] up);
    wire [8*RACKS*72-1:0] rear;
    genvar r,p,k;
    generate
        for(r=0;r<RACKS;r=r+1) begin:node_racks
            wire [8*72-1:0] far;
            hs_compute_rack #(.TRUNK_MM(TRUNK_MM),.PARITY(r%2)) rack(.far(far));
            for(p=0;p<8;p=p+1) begin:positions
                assign rear[(p*RACKS+r)*72+:72]=far[p*72+:72];
            end
        end
        for(k=0;k<4;k=k+1) begin:leaf_racks
            hs_leaf_rack #(.RACKS(RACKS),.PATCH_MM(PATCH_MM)) rack(
                .rear(rear[2*k*RACKS*72+:2*RACKS*72]),.up(up[8*k*D*4+:8*D*4]));
        end
    endgenerate
endmodule

// A node rack (a transparent container; PARITY is the rack's index mod 2, which sets its nodes' phases): 18 nodes, 9 NVLink switch trays and 8 vertical trunks of
// 18 four-lane cables, trunk p taking face p of every node. far[(p*18+n)*4+:4] is trunk p, node n.
(* rt_spec="hyperscale.compute_rack.v1" *)
module hs_compute_rack #(parameter TRUNK_MM=15000,PARITY=0)(inout wire [575:0] far);
    wire [18*32-1:0] nics;
    wire [1295:0] gpu_ports,switch_ports;
    // Source expansion orders gb200_tray_s0_0..17 lexicographically. This is
    // logical incidence identity, not an electrical lane or cartridge pinout.
    function integer source_compute_slot(input integer computer);
        begin
            source_compute_slot=computer<2 ? computer : computer>=10 ? computer-8 : computer+8;
        end
    endfunction
    genvar c,s,g,a,p,n;
    generate
        for(c=0;c<18;c=c+1) begin:computers
            hs_computer #(.PHASE((2*PARITY+c)%4)) unit(.nic(nics[c*32+:32]),.nvlink(gpu_ports[c*72+:72]));
        end
        for(s=0;s<9;s=s+1) begin:switches
            hs_switch_tray unit(.nvlink(switch_ports[s*144+:144]));
        end
        for(g=0;g<72;g=g+1) begin:gpus
            for(s=0;s<9;s=s+1) begin:trays
                for(a=0;a<2;a=a+1) begin:ordinals
                    hs_incidence link(.a(gpu_ports[g*18+s*2+a]),.b(switch_ports[s*144+(source_compute_slot(g/4)*4+g%4)*2+a]));
                end
            end
        end
        for(p=0;p<8;p=p+1) begin:trunks
            wire [71:0] near;
            for(n=0;n<18;n=n+1) begin:taps
                assign near[n*4+:4]=nics[n*32+p*4+:4];
            end
            hs_trunk #(.LENGTH_MM(TRUNK_MM)) trunk(.near(near),.far(far[p*72+:72]));
        end
    endgenerate
endmodule

// A trunk: one connector per node (a 4-lane cable), all in one module, so one failure unit.
module hs_trunk #(parameter LENGTH_MM=15000)(inout wire [71:0] near,far);
    genvar n;
    generate for(n=0;n<18;n=n+1) begin:cables
        hs_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[n*4+:4]));
    end endgenerate
endmodule

// A leaf rack: two patch groups (trunk positions 2k and 2k+1 of every node rack of the row). A
// group stands from U 1+g (2 PAIRS + 8): its panels (2U each), then its four leaves (2U each).
// rear[((g*RACKS+r)*18+n)*4+:4] is trunk 2k+g of node rack r, node n; up[((4g+o)*D+t)*4+:4] is up
// face t of leaf o of group g.
(* rt_spec="hyperscale.leaf_rack.v1" *)
module hs_leaf_rack #(parameter RACKS=10,PATCH_MM=1500,D=RACKS*9/2)(inout wire [2*RACKS*72-1:0] rear,inout wire [8*D*4-1:0] up);
    genvar g;
    generate for(g=0;g<2;g=g+1) begin:groups
        hs_group #(.RACKS(RACKS),.PATCH_MM(PATCH_MM)) group(.rear(rear[g*RACKS*72+:RACKS*72]),.up(up[g*4*D*4+:4*D*4]));
    end endgenerate
endmodule

// A patch group: the panels of the group (one per two node racks) and its four single-plane
// leaves. up[(o*D+f)*4+:4] is up face f of leaf o.
module hs_group #(parameter RACKS=10,PATCH_MM=1500,PAIRS=RACKS/2,D=PAIRS*9)(inout wire [RACKS*72-1:0] rear,inout wire [4*D*4-1:0] up);
    wire [4*D*4-1:0] legs;
    genvar j,o;
    generate
        for(j=0;j<PAIRS;j=j+1) begin:panels
            wire [143:0] down;
            hs_panel_tray #(.PATCH_MM(PATCH_MM)) tray(.rear(rear[j*144+:144]),.down(down));
            for(o=0;o<4;o=o+1) begin:faces
                assign legs[(o*D+9*j)*4+:36]=down[o*36+:36];
            end
        end
        for(o=0;o<4;o=o+1) begin:leaves
            wire [D*4-1:0] dn;
            wire [D*4-1:0] upl;
            assign dn=legs[o*D*4+:D*4];
            assign up[o*D*4+:D*4]=upl;
            hs_leaf #(.DOWN_FACES(D),.UP_FACES(D)) leaf(.down(dn),.up(upl));
        end
    endgenerate
endmodule

// A patch panel: a tray of the SKU hyperscale.tray_2u9.v1 holding 9 shuffle modules. Rear position
// q is the front face q mod 4 of module q div 4 (the trunk cable's own end); out face o of module m
// leaves on a patch cable to down[(o*9+m)*4+:4].
(* rt_spec="hyperscale.tray_2u9.v1" *)
module hs_panel_tray #(parameter PATCH_MM=1500)(inout wire [143:0] rear,down);
    genvar m,o;
    generate for(m=0;m<9;m=m+1) begin:slots
        wire [15:0] back;
        hs_shuffle part(.front(rear[m*16+:16]),.back(back));
        for(o=0;o<4;o=o+1) begin:legs
            hs_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(back[o*4+:4]),.b(down[(o*9+m)*4+:4]));
        end
    end endgenerate
endmodule

// A row-end tray of the SKU hyperscale.tray_1u8.v1: POPULATED two-face shuffle parts side by side,
// slot s holding one part; per part a 4-lane patch cable from each of its two in faces and a
// 4-lane trunk on each of its two out faces.
(* rt_spec="hyperscale.tray_1u8.v1" *)
module hs_eor_tray #(parameter POPULATED=8,PATCH_MM=15000,TRUNK_MM=175000)(inout wire [POPULATED*8-1:0] leaf,far);
    if(POPULATED>8) begin:overfull
        rt_error_hs_row_end_tray_holds_at_most_8_parts fail();
    end
    genvar s,i,o;
    generate for(s=0;s<POPULATED;s=s+1) begin:slots
        wire [7:0] front,back;
        hs_shuffle2 part(.front(front),.back(back));
        for(i=0;i<2;i=i+1) begin:patches
            hs_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(leaf[s*8+i*4+:4]),.b(front[i*4+:4]));
        end
        for(o=0;o<2;o=o+1) begin:trunks
            hs_lane_cable #(.LENGTH_MM(TRUNK_MM)) trunk(.a(back[o*4+:4]),.b(far[s*8+o*4+:4]));
        end
    end endgenerate
endmodule

// A row-end rack of one row pair: PL planes (a group of the pair's planes), per plane and up face t
// one part idx = Pl*D+t, in tray idx div 8, slot idx mod 8. In face i of the part is up face t of
// the leaf of that plane in row i of the pair: leaf[(i*PARTS+idx)*4+:4]. far[(idx*2+o)*4+:4] is
// trunk T = 2t+o of the plane.
(* rt_spec="hyperscale.eor_rack.v1" *)
module hs_eor_rack #(parameter PL=8,D=45,PATCH_MM=15000,TRUNK_MM=175000,RACK_UNITS=48,
    PARTS=PL*D,TRAYS=(PARTS+7)/8)(inout wire [2*PARTS*4-1:0] leaf,inout wire [PARTS*8-1:0] far);
    genvar x,s,i;
    generate
        if(TRAYS>RACK_UNITS) begin:too_many_trays
            rt_error_hs_row_end_rack_trays_exceed_the_rack_height guard();
        end
        for(x=0;x<TRAYS;x=x+1) begin:trays
            localparam POP=(PARTS-8*x)<8 ? (PARTS-8*x) : 8;
            wire [POP*8-1:0] lf;
            for(s=0;s<POP;s=s+1) begin:slots
                for(i=0;i<2;i=i+1) begin:faces
                    assign lf[s*8+i*4+:4]=leaf[(i*PARTS+8*x+s)*4+:4];
                end
            end
            hs_eor_tray #(.POPULATED(POP),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM)) tray(.leaf(lf),.far(far[x*64+:POP*8]));
        end
    endgenerate
endmodule

// A spine hall: the spines of every plane for the CH classes this spine hall holds, in racks of SPR
// spines. Input trunk[((P*CH+c)*PAIRS+w)*4+:4] is class c of plane P of row pair w. A plane with
// PAIRS > 2 CELL has C = PAIRS / CELL cells and, per class, C/2 spines: class c uses round
// RND = c mod (C-1) of the circle-method round robin (spine 0: cells RND and C-1; spine k = 1 ..
// C/2-1: cells (RND-k) mod (C-1) and (RND+k) mod (C-1)); a face is CELL slot + e for the pair at
// offset e of the cell in slot. A plane that fits (PAIRS <= 2 CELL) has one spine per class with
// face w on pair w. Spine index (P*CH+c)*M+k.
(* rt_spec="hyperscale.scope.spine_hall.v1" *)
module hs_spine_hall #(parameter CH=23,PAIRS=768,CELL=64,
    MULTI=(PAIRS>2*CELL ? 1 : 0),C=PAIRS/CELL,M=(PAIRS>2*CELL ? C/2 : 1),
    FACES=(PAIRS>2*CELL ? 2*CELL : PAIRS),
    F=(FACES<=2 ? 2 : FACES<=4 ? 4 : FACES<=8 ? 8 : FACES<=16 ? 16 : FACES<=32 ? 32 : FACES<=64 ? 64 : 128),
    PORTS=(FACES+1)/2,
    SPR=48/(2+(F+23)/24),
    SPINES=32*CH*M,
    RACKS=(SPINES+SPR-1)/SPR)(inout wire [32*CH*PAIRS*4-1:0] trunk);
    wire [SPINES*FACES*4-1:0] faces;
    genvar P,c,k,x;
    generate
        if(FACES>128) begin:too_many_faces
            rt_error_hs_spine_faces_exceed_the_largest_enumerated_frame guard();
        end
        if(PORTS>64) begin:too_many_cages
            rt_error_hs_spine_cages_exceed_the_64_of_the_switch guard();
        end
        for(P=0;P<32;P=P+1) begin:planes
            for(c=0;c<CH;c=c+1) begin:classes
                if(MULTI) begin:cells
                    for(k=0;k<M;k=k+1) begin:matches
                        assign faces[(((P*CH+c)*M+k)*FACES)*4+:CELL*4]=trunk[((P*CH+c)*PAIRS+(k==0 ? c%(C-1) : (c%(C-1)-k+C-1)%(C-1))*CELL)*4+:CELL*4];
                        assign faces[(((P*CH+c)*M+k)*FACES+CELL)*4+:CELL*4]=trunk[((P*CH+c)*PAIRS+(k==0 ? C-1 : (c%(C-1)+k)%(C-1))*CELL)*4+:CELL*4];
                    end
                end else begin:whole
                    assign faces[((P*CH+c)*FACES)*4+:FACES*4]=trunk[((P*CH+c)*PAIRS)*4+:PAIRS*4];
                end
            end
        end
        for(x=0;x<RACKS;x=x+1) begin:racks
            hs_spine_rack #(.SPINES((SPINES-SPR*x)<SPR ? (SPINES-SPR*x) : SPR),.FACES(FACES),.F(F)) rack(
                .trunk(faces[x*SPR*FACES*4+:((SPINES-SPR*x)<SPR ? (SPINES-SPR*x) : SPR)*FACES*4]));
        end
    endgenerate
endmodule

// A spine rack: SPINES spines, each with a patch frame whose front position w is the trunk of face
// w and whose back position w patches (15 m) to spine face w. A spine is 2U and its frame
// ceil(F/24) units, one above the other, the frame below.
(* rt_spec="hyperscale.spine_rack.v1" *)
module hs_spine_rack #(parameter SPINES=6,FACES=128,F=128,PATCH_MM=15000,PORTS=(FACES+1)/2)(inout wire [SPINES*FACES*4-1:0] trunk);
    genvar s,w;
    generate for(s=0;s<SPINES;s=s+1) begin:spines
        wire [F*4-1:0] fr,bk;
        wire [PORTS*8-1:0] sp;
        assign fr[0+:FACES*4]=trunk[s*FACES*4+:FACES*4];
        for(w=0;w<FACES;w=w+1) begin:faces
            hs_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(bk[w*4+:4]),.b(sp[w*4+:4]));
        end
        hs_frame #(.F(F)) frame(.front(fr),.back(bk));
        hs_spine #(.PORTS(PORTS)) spine(.p(sp));
    end endgenerate
endmodule
