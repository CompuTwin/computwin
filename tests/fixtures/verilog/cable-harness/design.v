// RT-ARCH-105 illustrative fixture: one MPO8 switch face fans out through a
// passive harness to four LC-duplex servers. Not a vendor product claim.
(* blackbox, rt_spec = "fixture.harness_leaf.v1" *)
module harness_leaf(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.server100.v1" *)
module server100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.mpo8_lc4.v1" *)
module mpo8_lc4(inout wire [3:0] a, inout wire [3:0] b); endmodule

module design;
    wire [3:0] face, host;
    harness_leaf leaf(.f0(face));
    mpo8_lc4 harness(.a(face), .b(host));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
    end endgenerate
endmodule
