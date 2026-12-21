// The CPU die of the site-to-die-fursoy variant: a chip top around the Fursoy Slice-1 SoC.
//
// WHAT IS UPSTREAM AND WHAT IS NOT. `fursoy_s1_soc` (vendor/fursoy-cpu/rtl, Apache-2.0,
// FURSOY/fursoy-cpu at e0233f43) is instantiated here unchanged. Everything else in this file
// is chip-level glue AUTHORED IN THIS REPOSITORY; it is not part of upstream and upstream does
// not claim it. Upstream's SoC ports are a simulation-facing interface (a parallel UART byte, a
// 512-bit-line DRAM controller interface, thousands of bits of observability), not a chip
// pinout, so a real die needs the glue below:
//
//   - clock and an active-low reset pin, converted to the SoC's active-high `rst_i`;
//   - `frontend_en_i` tied high (autonomous fetch through the L1I);
//   - interrupt sources tied off, except one `ext_irq` pin that feeds `irq_external_i`
//     through a two-flop synchronizer;
//   - a UART serializer (16-byte FIFO, then 1 start bit (0), 8 data bits least significant
//     first, 1 stop bit (1), CLKS_PER_BIT clocks per bit) so the die has one serial `uart_tx`
//     pin. The SoC has no UART receive path, so there is no `uart_rx` pin. A byte that arrives
//     with the FIFO full is dropped: the glue has no flow control because the SoC offers none;
//   - a bypass-only test port (`tck`, `tms`, `tdi`, `tdo`): `tdo` repeats `tdi` one `tck`
//     later, as in the site-to-die core, so the recovery domain reaches the die;
//   - `vdd`, the core-rail supply pin; no logic reads it, it is a port so the model can bind
//     the rail to the die;
//   - the SoC's retirement, CSR and performance observability outputs are left unconnected
//     inside the chip and are not pinned out; its testbench probe inputs (`test_csr_*`,
//     `uop0_*`, `uop1_*`, `probe_paddr_i`) are tied to zero because autonomous fetch is on;
//   - the 512-bit-line DRAM controller interface is pinned out one for one (1091 pins), to the
//     DRAM die on the same package (rtl/fs_dram.v), plus a forwarded clock and reset for that
//     die (`dram_clk`, `dram_rst_n`, 2 pins): 1093 die-to-die pins. Names drop the `_i`/`_o`
//     suffix.
//
// The body is left to simulation. This module is a `blackbox`, so CompuTwin reads only its
// ports and binds them to the specification `site-to-die-fursoy.chip.v1`; the SystemVerilog
// beneath it is never parsed by the CompuTwin frontend. See SIMULATE.md for compiling it.
(* blackbox, rt_spec = "site-to-die-fursoy.chip.v1" *)
module fs_chip #(parameter CLKS_PER_BIT = 16) (
    input  wire         clk,
    input  wire         rst_n,
    input  wire         ext_irq,
    output reg          uart_tx,
    input  wire         tck,
    input  wire         tms,
    input  wire         tdi,
    output reg          tdo,
    input  wire         vdd,

    // Die-to-die link to the DRAM die: forwarded clock and reset
    output wire         dram_clk,
    output wire         dram_rst_n,

    // DRAM controller interface, chip to DRAM die
    output wire         dram_req_valid,
    output wire         dram_req_write,
    output wire [49:0]  dram_req_addr,
    output wire [511:0] dram_req_wdata,
    output wire [2:0]   dram_req_mid,
    output wire [1:0]   dram_req_tag,
    output wire         dram_rd_rsp_ready,

    // DRAM controller interface, DRAM die to chip
    input  wire         dram_req_ready,
    input  wire         dram_rd_rsp_valid,
    input  wire [2:0]   dram_rd_rsp_mid,
    input  wire [1:0]   dram_rd_rsp_tag,
    input  wire [511:0] dram_rd_rsp_data,
    input  wire         dram_rd_rsp_error,
    input  wire         dram_wr_rsp_valid
);
    // ---- reset and external interrupt synchronizers ----
    reg [1:0] irq_sync;
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) irq_sync <= 2'b00;
        else        irq_sync <= {irq_sync[0], ext_irq};
    end
    wire rst = ~rst_n;
    assign dram_clk = clk;
    assign dram_rst_n = rst_n;

    // ---- the unchanged upstream SoC ----
    wire        soc_uart_valid;
    wire [7:0]  soc_uart_data;

    fursoy_s1_soc soc (
        .clk_i                (clk),
        .rst_i                (rst),
        .frontend_en_i        (1'b1),
        .irq_sources_i        (32'd0),
        .irq_external_i       (irq_sync[1]),
        .uart_tx_valid_o      (soc_uart_valid),
        .uart_tx_data_o       (soc_uart_data),

        .dram_req_valid_o     (dram_req_valid),
        .dram_req_ready_i     (dram_req_ready),
        .dram_req_write_o     (dram_req_write),
        .dram_req_addr_o      (dram_req_addr),
        .dram_req_wdata_o     (dram_req_wdata),
        .dram_req_mid_o       (dram_req_mid),
        .dram_req_tag_o       (dram_req_tag),
        .dram_rd_rsp_valid_i  (dram_rd_rsp_valid),
        .dram_rd_rsp_ready_o  (dram_rd_rsp_ready),
        .dram_rd_rsp_mid_i    (dram_rd_rsp_mid),
        .dram_rd_rsp_tag_i    (dram_rd_rsp_tag),
        .dram_rd_rsp_data_i   (dram_rd_rsp_data),
        .dram_rd_rsp_error_i  (dram_rd_rsp_error),
        .dram_wr_rsp_valid_i  (dram_wr_rsp_valid),

        // testbench probes: unused with autonomous fetch
        .test_csr_we_i        (1'b0),
        .test_csr_addr_i      (12'd0),
        .test_csr_wdata_i     (64'd0),
        .uop0_valid_i         (1'b0),
        .uop0_rs1_i           (5'd0),
        .uop0_rs2_i           (5'd0),
        .uop0_rd_i            (5'd0),
        .uop0_class_i         (4'd0),
        .uop0_subop_i         (8'd0),
        .uop0_imm_i           (64'd0),
        .uop0_use_imm_i       (1'b0),
        .uop0_pc_i            (64'd0),
        .uop1_valid_i         (1'b0),
        .uop1_rs1_i           (5'd0),
        .uop1_rs2_i           (5'd0),
        .uop1_rd_i            (5'd0),
        .uop1_class_i         (4'd0),
        .uop1_subop_i         (8'd0),
        .uop1_imm_i           (64'd0),
        .uop1_use_imm_i       (1'b0),
        .uop1_pc_i            (64'd0),
        .probe_paddr_i        (8'd0)
        // Every other output (retire_*, csr_*, mcycle_o, minstret_o, cpi_category_o,
        // raw_event_pulse_o, rename_ack_o, probe_pdata_o, rob_count_o, dispatch_ready_o,
        // arat_map_o, diag_*) is left unconnected: it is not pinned out.
    );

    // ---- UART serializer: FIFO of bytes, then one framed byte at a time ----
    reg [7:0] fifo [0:15];
    reg [3:0] wr_ptr, rd_ptr;
    reg [4:0] fill;
    reg [9:0] frame;          // {stop, data[7:0], start}, shifted out low bit first
    reg [3:0] bits_left;      // 0 when idle
    reg [7:0] clk_div;
    wire      pop = (bits_left == 4'd0) && (fill != 5'd0);
    wire      push = soc_uart_valid && (fill != 5'd16);

    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            wr_ptr <= 4'd0;
            rd_ptr <= 4'd0;
            fill <= 5'd0;
            frame <= 10'h3ff;
            bits_left <= 4'd0;
            clk_div <= 8'd0;
            uart_tx <= 1'b1;
        end else begin
            if (push) begin
                fifo[wr_ptr] <= soc_uart_data;
                wr_ptr <= wr_ptr + 4'd1;
            end
            fill <= fill + {4'd0, push} - {4'd0, pop};
            if (bits_left == 4'd0) begin
                uart_tx <= 1'b1;
                if (pop) begin
                    frame <= {1'b1, fifo[rd_ptr], 1'b0};
                    rd_ptr <= rd_ptr + 4'd1;
                    bits_left <= 4'd10;
                    clk_div <= 8'd0;
                    uart_tx <= 1'b0;
                end
            end else if (clk_div == CLKS_PER_BIT - 1) begin
                clk_div <= 8'd0;
                frame <= {1'b1, frame[9:1]};
                uart_tx <= (bits_left == 4'd1) ? 1'b1 : frame[1];
                bits_left <= bits_left - 4'd1;
            end else begin
                clk_div <= clk_div + 8'd1;
            end
        end
    end

    // ---- bypass-only test port ----
    always @(posedge tck) tdo <= tdi;
endmodule
