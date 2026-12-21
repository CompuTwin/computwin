
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *)
module fiber0(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber1.v1" *)
module fiber1(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
    wire l0, r0, l1, r1;
    server left0(.uplink(l0)); server right0(.uplink(r0));
    server left1(.uplink(l1)); server right1(.uplink(r1));
    fiber0 cable0(.a(l0), .b(r0));
    fiber1 cable1(.a(l1), .b(r1));
endmodule
module design; site site(); endmodule
