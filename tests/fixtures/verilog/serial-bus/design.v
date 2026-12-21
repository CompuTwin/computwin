// A small embedded system (RT-ARCH-744, RT-ARCH-740): two boards joined by one cord per serial
// protocol (uart, i2c, spi, i2s, sd), each on an authored electrical connector (Jst3, Jst4).
(* blackbox, rt_spec = "fixture.mcu_a.v1" *) module mcu_a(inout wire [4:0] q); endmodule
(* blackbox, rt_spec = "fixture.mcu_b_card.v1" *) module mcu_b_card(inout wire [4:0] q); endmodule
(* blackbox, rt_spec = "fixture.cord_uart.v1" *) module cord_uart(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.cord_i2c.v1" *) module cord_i2c(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.cord_spi.v1" *) module cord_spi(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.cord_i2s.v1" *) module cord_i2s(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.cord_sd.v1" *) module cord_sd(inout wire a, b); endmodule
(* rt_spec = "fixture.mcu_b.v1" *)
module mcu_b(inout wire [4:0] u);
    mcu_b_card k(.q(u));
endmodule
module design;
    wire [4:0] x, y;
    mcu_a a(.q(x));
    mcu_b b(.u(y));
    cord_uart c0(.a(x[0]), .b(y[0]));
    cord_i2c c1(.a(x[1]), .b(y[1]));
    cord_spi c2(.a(x[2]), .b(y[2]));
    cord_i2s c3(.a(x[3]), .b(y[3]));
    cord_sd c4(.a(x[4]), .b(y[4]));
endmodule
