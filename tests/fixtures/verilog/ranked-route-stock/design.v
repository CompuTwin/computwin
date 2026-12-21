
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *)
module link(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
    wire l0, r0;
    server left0(.uplink(l0)); server right0(.uplink(r0));
    link link0(.a(l0), .b(r0));
endmodule
module design; site site(); endmodule
