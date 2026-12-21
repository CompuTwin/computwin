// One 800G computer and one switch, each with a lane panel (two MPO8 fronts, eight LC backs), joined by eight LC trunks.
(* blackbox, rt_spec="ltp.computer.v1" *) module ltp_computer(inout wire [7:0] p); endmodule
(* blackbox, rt_spec="ltp.leaf.v1" *) module ltp_leaf(inout wire [7:0] p); endmodule
(* blackbox, rt_spec="ltp.panel.v1" *) module ltp_panel(inout wire [7:0] front, back); endmodule
(* blackbox, rt_spec="ltp.patch.v1" *) module ltp_patch(inout wire [3:0] a, b); endmodule
(* blackbox, rt_spec="ltp.trunk.v1" *) module ltp_trunk(inout wire a, b); endmodule
(* rt_spec="ltp.src_rack.v1" *) module ltp_src_rack(inout wire [7:0] p);
    wire [7:0] lanes, front;
    ltp_computer node(.p(lanes));
    ltp_panel pp(.front(front), .back(p));
    genvar f;
    generate for (f = 0; f < 2; f = f + 1) begin: patches
        ltp_patch cable(.a(lanes[f*4 +: 4]), .b(front[f*4 +: 4]));
    end endgenerate
endmodule
(* rt_spec="ltp.dst_rack.v1" *) module ltp_dst_rack(inout wire [7:0] p);
    wire [7:0] lanes, front;
    ltp_leaf leaf(.p(lanes));
    ltp_panel pp(.front(front), .back(p));
    genvar f;
    generate for (f = 0; f < 2; f = f + 1) begin: patches
        ltp_patch cable(.a(lanes[f*4 +: 4]), .b(front[f*4 +: 4]));
    end endgenerate
endmodule
module design;
    wire [7:0] t, u;
    ltp_src_rack SRC(.p(t));
    ltp_dst_rack DST(.p(u));
    genvar i;
    generate for (i = 0; i < 8; i = i + 1) begin: trunks
        ltp_trunk trunk(.a(t[i]), .b(u[i]));
    end endgenerate
endmodule
