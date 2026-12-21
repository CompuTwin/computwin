
(* blackbox, rt_spec = "fixture.host2.v1" *)
module host2(inout wire [1:0] f0); endmodule
(* blackbox, rt_spec = "fixture.host1.v1" *)
module host1(inout wire [0:0] f0); endmodule
(* blackbox, rt_spec = "fixture.cable_2_2.v1" *)
module cable_2_2(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.cable_2_1x2.v1" *)
module cable_2_1x2(inout wire [1:0] a, inout wire [0:0] b, inout wire [0:0] c); endmodule

(* blackbox, rt_spec = "fixture.lead.v1" *)
module lead_cable(inout wire [1:0] a, inout wire [0:0] b); endmodule
module design;
    wire [1:0] face;
    wire [0:0] tray;
    host2 spine(.f0(face));
    host1 mgmt(.f0(tray));
    lead_cable lead(.a(face), .b(tray));
endmodule
