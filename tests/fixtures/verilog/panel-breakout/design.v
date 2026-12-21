// Illustrative breakout panel fixture: one leaf switch rack and one compute rack, each
// with a 1:4 MPO8-to-LC breakout panel, joined by LC trunks. Not a vendor claim.
(* blackbox, rt_spec="fixture.leaf.v1" *)
module leaf(inout wire [3:0] p0, p1, p2, p3); endmodule
(* blackbox, rt_spec="fixture.node.v1" *)
module node(inout wire [3:0] n0, n1); endmodule
(* blackbox, rt_spec="fixture.patch8.v1" *)
module patch8(inout wire [3:0] a, b); endmodule
(* blackbox, rt_spec="fixture.trunk.v1" *)
module trunk(inout wire a, b); endmodule
(* blackbox, rt_spec="fixture.breakout_panel.v1" *)
module breakout_panel(inout wire [15:0] front, inout wire [15:0] back); endmodule

(* rt_spec="fixture.rack.v1" *)
module src_rack(inout wire [15:0] trunks);
    wire [15:0] face, host;
    leaf sw(.p0(host[3:0]), .p1(host[7:4]), .p2(host[11:8]), .p3(host[15:12]));
    breakout_panel pp1(.front(face), .back(trunks));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: patches
        patch8 patch(.a(host[4*i +: 4]), .b(face[4*i +: 4]));
    end endgenerate
endmodule

(* rt_spec="fixture.rack.v1" *)
module dst_rack(inout wire [15:0] trunks);
    wire [15:0] face, host;
    node node0(.n0(host[3:0]), .n1(host[7:4]));
    node node1(.n0(host[11:8]), .n1(host[15:12]));
    breakout_panel pp1(.front(face), .back(trunks));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: patches
        patch8 patch(.a(host[4*i +: 4]), .b(face[4*i +: 4]));
    end endgenerate
endmodule

module design;
    wire [15:0] src_trunks, dst_trunks;
    src_rack SRC_RACK(.trunks(src_trunks));
    dst_rack DST_RACK(.trunks(dst_trunks));
    genvar i;
    generate for (i = 0; i < 16; i = i + 1) begin: trunks
        trunk t(.a(src_trunks[i]), .b(dst_trunks[i]));
    end endgenerate
endmodule
