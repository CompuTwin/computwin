
(* blackbox, rt_spec = "fixture.node4.v1" *)
module node4(inout wire [3:0] p, inout wire x); endmodule
(* blackbox, rt_spec = "fixture.trace.v1" *)
module trace(inout wire a, inout wire b); endmodule
(* rt_spec = "fixture.carrier8.v1" *)
module carrier8(inout wire [7:0] f0);
    wire x0, x1;
    node4 h0(.p(f0[3:0]), .x(x0));
    node4 h1(.p(f0[7:4]), .x(x1));
    trace link(.a(x0), .b(x1));
endmodule
(* blackbox, rt_spec = "fixture.spine16.v1" *)
module spine16(inout wire [7:0] f0); endmodule
(* blackbox, rt_spec = "fixture.leaf8.v1" *)
module leaf8(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.mpo16_2xmpo8.v1" *)
module mpo16_2xmpo8(inout wire [7:0] a, inout wire [3:0] b, inout wire [3:0] c); endmodule

(* rt_spec = "fixture.rack.v1" *)
module cell;
    wire [7:0] face;
    wire [3:0] l0f, l1f;
    carrier8 carrier(.f0(face));
    leaf8 leaf0(.f0(l0f));
    leaf8 leaf1(.f0(l1f));
    mpo16_2xmpo8 harness(.a(face), .b(l0f), .c(l1f));
endmodule
module design;
    cell c0();
endmodule
