
(* blackbox, rt_spec = "fixture.spine16.v1" *)
module spine16(inout wire [7:0] f0); endmodule
(* blackbox, rt_spec = "fixture.leaf8.v1" *)
module leaf8(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.mpo16_2xmpo8.v1" *)
module mpo16_2xmpo8(inout wire [7:0] a, inout wire [3:0] b, inout wire [3:0] c); endmodule

module design;
    wire [7:0] face;
    wire [3:0] l0f, l1f, loose;
    spine16 spine(.f0(face));
    leaf8 leaf0(.f0(l0f));
    leaf8 leaf1(.f0(l1f));
    mpo16_2xmpo8 harness(.a(face), .b(l0f), .c(l1f));
endmodule
