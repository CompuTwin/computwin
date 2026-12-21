// A two-device design with one cord whose two ends differ (RT-ARCH-974): a USB-style cord with a
// plug on end a and a receptacle on end b, between a switch and a card carried by a computer.
(* blackbox, rt_spec = "fixture.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fixture.card.v1" *) module card(inout wire q); endmodule
(* blackbox, rt_spec = "fixture.cord.v1" *) module cord(inout wire a, b); endmodule
(* rt_spec = "fixture.computer.v1" *)
module host(inout wire u);
    card k(.q(u));
endmodule
module design;
    wire x, y;
    sw s(.q(x));
    host h(.u(y));
    cord c(.a(x), .b(y));
endmodule
