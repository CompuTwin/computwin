// The package of the site-to-die-fursoy variant: two dies on one package.
//
// The CPU die (rtl/fs_chip.v: the Fursoy Slice-1 SoC with authored chip glue) and an
// illustrative DRAM die (rtl/fs_dram.v) sit side by side. The SoC's 512-bit-line DRAM
// controller interface is not pinned out to the board: it is a 1093-bit die-to-die link
// between the two dies, one two-port `fs_d2d` module per bit (an `internal_link`, as a board
// trace is). A package holds dies the same way a board holds parts. Balls export the CPU
// die's clock, reset, external interrupt, UART, JTAG and core rail and the DRAM die's rail.
//
// The widths below are the table in gen_specs.py; a test compares them.

(* blackbox, rt_spec = "site-to-die-fursoy.d2d.v1" *)
module fs_d2d(inout wire a, b); endmodule

(* rt_spec = "site-to-die-fursoy.package.v1" *)
module fs_package(inout wire clk, rst_n, ext_irq, uart_tx, tck, tms, tdi, tdo, input wire vdd, vddq);
    // chip -> DRAM die
    wire         c_clk, c_rst_n, c_req_valid, c_req_write, c_rd_rsp_ready;
    wire [49:0]  c_req_addr;
    wire [511:0] c_req_wdata;
    wire [2:0]   c_req_mid;
    wire [1:0]   c_req_tag;
    wire         d_clk, d_rst_n, d_req_valid, d_req_write, d_rd_rsp_ready;
    wire [49:0]  d_req_addr;
    wire [511:0] d_req_wdata;
    wire [2:0]   d_req_mid;
    wire [1:0]   d_req_tag;
    // DRAM die -> chip
    wire         c_req_ready, c_rd_rsp_valid, c_rd_rsp_error, c_wr_rsp_valid;
    wire [2:0]   c_rd_rsp_mid;
    wire [1:0]   c_rd_rsp_tag;
    wire [511:0] c_rd_rsp_data;
    wire         d_req_ready, d_rd_rsp_valid, d_rd_rsp_error, d_wr_rsp_valid;
    wire [2:0]   d_rd_rsp_mid;
    wire [1:0]   d_rd_rsp_tag;
    wire [511:0] d_rd_rsp_data;

    fs_chip die(.clk(clk), .rst_n(rst_n), .ext_irq(ext_irq), .uart_tx(uart_tx),
                .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd),
                .dram_clk(c_clk), .dram_rst_n(c_rst_n),
                .dram_req_valid(c_req_valid), .dram_req_write(c_req_write),
                .dram_req_addr(c_req_addr), .dram_req_wdata(c_req_wdata),
                .dram_req_mid(c_req_mid), .dram_req_tag(c_req_tag),
                .dram_rd_rsp_ready(c_rd_rsp_ready),
                .dram_req_ready(c_req_ready), .dram_rd_rsp_valid(c_rd_rsp_valid),
                .dram_rd_rsp_mid(c_rd_rsp_mid), .dram_rd_rsp_tag(c_rd_rsp_tag),
                .dram_rd_rsp_data(c_rd_rsp_data), .dram_rd_rsp_error(c_rd_rsp_error),
                .dram_wr_rsp_valid(c_wr_rsp_valid));

    fs_dram dram(.dram_clk(d_clk), .dram_rst_n(d_rst_n), .vdd(vddq),
                 .dram_req_valid(d_req_valid), .dram_req_write(d_req_write),
                 .dram_req_addr(d_req_addr), .dram_req_wdata(d_req_wdata),
                 .dram_req_mid(d_req_mid), .dram_req_tag(d_req_tag),
                 .dram_rd_rsp_ready(d_rd_rsp_ready),
                 .dram_req_ready(d_req_ready), .dram_rd_rsp_valid(d_rd_rsp_valid),
                 .dram_rd_rsp_mid(d_rd_rsp_mid), .dram_rd_rsp_tag(d_rd_rsp_tag),
                 .dram_rd_rsp_data(d_rd_rsp_data), .dram_rd_rsp_error(d_rd_rsp_error),
                 .dram_wr_rsp_valid(d_wr_rsp_valid));

    // ---- die-to-die link, chip to DRAM die (572 bits) ----
    fs_d2d clk_link(.a(c_clk), .b(d_clk));
    fs_d2d rst_n_link(.a(c_rst_n), .b(d_rst_n));
    fs_d2d req_valid_link(.a(c_req_valid), .b(d_req_valid));
    fs_d2d req_write_link(.a(c_req_write), .b(d_req_write));
    fs_d2d rd_rsp_ready_link(.a(c_rd_rsp_ready), .b(d_rd_rsp_ready));
    genvar i;
    for (i = 0; i < 50; i = i + 1) begin : req_addr
        fs_d2d link(.a(c_req_addr[i]), .b(d_req_addr[i]));
    end
    for (i = 0; i < 512; i = i + 1) begin : req_wdata
        fs_d2d link(.a(c_req_wdata[i]), .b(d_req_wdata[i]));
    end
    for (i = 0; i < 3; i = i + 1) begin : req_mid
        fs_d2d link(.a(c_req_mid[i]), .b(d_req_mid[i]));
    end
    for (i = 0; i < 2; i = i + 1) begin : req_tag
        fs_d2d link(.a(c_req_tag[i]), .b(d_req_tag[i]));
    end

    // ---- die-to-die link, DRAM die to chip (521 bits) ----
    fs_d2d req_ready_link(.a(d_req_ready), .b(c_req_ready));
    fs_d2d rd_rsp_valid_link(.a(d_rd_rsp_valid), .b(c_rd_rsp_valid));
    fs_d2d rd_rsp_error_link(.a(d_rd_rsp_error), .b(c_rd_rsp_error));
    fs_d2d wr_rsp_valid_link(.a(d_wr_rsp_valid), .b(c_wr_rsp_valid));
    for (i = 0; i < 3; i = i + 1) begin : rd_rsp_mid
        fs_d2d link(.a(d_rd_rsp_mid[i]), .b(c_rd_rsp_mid[i]));
    end
    for (i = 0; i < 2; i = i + 1) begin : rd_rsp_tag
        fs_d2d link(.a(d_rd_rsp_tag[i]), .b(c_rd_rsp_tag[i]));
    end
    for (i = 0; i < 512; i = i + 1) begin : rd_rsp_data
        fs_d2d link(.a(d_rd_rsp_data[i]), .b(c_rd_rsp_data[i]));
    end
endmodule
