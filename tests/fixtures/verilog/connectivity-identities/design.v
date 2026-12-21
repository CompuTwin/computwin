// RT-ARCH-122/123 dialect fixture: cross-module connections, a generate loop,
// an explicit port map, a constant slice alias and exported wrapper terminals
// all resolve to typed native identities. Every physical fact comes from
// devices.json; the HDL only declares structure.
(* blackbox, rt_spec = "fixture.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.leaf4.v1" *)
module leaf4(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "fixture.fiber.v1" *)
module fiber(inout wire a, b); endmodule

// A specified rack whose two terminals export the generated servers' NICs.
(* rt_spec = "fixture.rack.v1" *)
module rack2(inout wire [1:0] up);
    genvar i;
    generate for (i = 0; i < 2; i = i + 1) begin : hosts
        server server(.uplink(up[i]));
    end endgenerate
endmodule

module design;
    wire [1:0] r_up;
    wire [3:0] sw_p;
    wire [1:0] sw_hi;
    rack2 r(.up(r_up));
    leaf4 sw(.p(sw_p));
    // A constant slice alias of the switch's upper two ports: no new endpoint.
    assign sw_hi = sw_p[3:2];
    fiber c0(.a(r_up[0]), .b(sw_hi[0]));
    fiber c1(.a(r_up[1]), .b(sw_hi[1]));
endmodule
