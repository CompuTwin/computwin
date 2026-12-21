// The die RTL on its own, inside its package: the smallest design that makes the engine
// read the real RTL in ../rtl/st_core.v. It shares the package and die specifications of the
// reference design (../package.json), so its pin map is the reference design's.
(* rt_spec = "site-to-die.package.v1" *)
module st_package(inout wire clk, rst_n, rx, tx, tck, tms, tdi, tdo, input wire vdd);
    st_core die(.clk(clk), .rst_n(rst_n), .rx(rx), .tx(tx),
                .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));
endmodule

module design;
    wire clk, rst_n, rx, tx, tck, tms, tdi, tdo, vdd;
    st_package pkg(.clk(clk), .rst_n(rst_n), .rx(rx), .tx(tx),
                   .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));
endmodule
