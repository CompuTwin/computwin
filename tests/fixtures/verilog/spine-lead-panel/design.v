
(* blackbox, rt_spec = "fixture.host2.v1" *)
module host2(inout wire [1:0] f0); endmodule
(* blackbox, rt_spec = "fixture.host1.v1" *)
module host1(inout wire [0:0] f0); endmodule
(* blackbox, rt_spec = "fixture.cable_2_2.v1" *)
module cable_2_2(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.cable_2_1x2.v1" *)
module cable_2_1x2(inout wire [1:0] a, inout wire [0:0] b, inout wire [0:0] c); endmodule

(* blackbox, rt_spec = "fixture.straight.v1" *)
module straight(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.panel2.v1" *)
module panel2(inout wire [1:0] front, inout wire [1:0] back); endmodule

(* rt_spec = "fixture.rack.v1" *)
module hall;
    wire [1:0] l0, pf, pb;
    wire [0:0] s0, s1;
    host2 leaf(.f0(l0));
    host1 spine0(.f0(s0));
    host1 spine1(.f0(s1));
    straight t(.a(l0), .b(pf));
    panel2 sh(.front(pf), .back(pb));
    cable_2_1x2 lead(.a(pb), .b(s0), .c(s1));
endmodule
module design; hall h(); endmodule
