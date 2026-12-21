// The package with both dies on its own, no board and no rack: the smallest design that makes
// the engine read the real chip top and DRAM die ports (../rtl) and the die-to-die link
// (../package.v). It shares the specifications of the reference design (../fursoy-package.json).
module design;
    wire clk, rst_n, ext_irq, uart_tx, tck, tms, tdi, tdo, vdd, vddq;
    fs_package pkg(.clk(clk), .rst_n(rst_n), .ext_irq(ext_irq), .uart_tx(uart_tx),
                   .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd), .vddq(vddq));
endmodule
