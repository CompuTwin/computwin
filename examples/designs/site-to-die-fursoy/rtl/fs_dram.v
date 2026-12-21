// The DRAM die of the site-to-die-fursoy variant: an illustrative stand-in, not a vendor part.
//
// It is the far end of the 512-bit-line controller interface of the Fursoy Slice-1 SoC
// (`fursoy_s1_soc`, see rtl/fs_chip.v): the pin names are the SoC's with the `_i`/`_o` suffix
// dropped, the direction is mirrored. Authored in this repository; no upstream or vendor
// content. The model reads only its ports and binds them to `site-to-die-fursoy.dram.v1`.
//
// The body is a toy for simulation, not a memory controller: 64 lines of 512 bits (the line
// address wraps), one request at a time, a read answers two clocks after it is accepted with
// the request's master id and tag, a write is acknowledged the same way. Fixed latency, no
// refresh, no error ever.
(* blackbox, rt_spec = "site-to-die-fursoy.dram.v1" *)
module fs_dram (
    input  wire         dram_clk,
    input  wire         dram_rst_n,
    input  wire         vdd,

    // from the CPU die
    input  wire         dram_req_valid,
    input  wire         dram_req_write,
    input  wire [49:0]  dram_req_addr,
    input  wire [511:0] dram_req_wdata,
    input  wire [2:0]   dram_req_mid,
    input  wire [1:0]   dram_req_tag,
    input  wire         dram_rd_rsp_ready,

    // to the CPU die
    output wire         dram_req_ready,
    output reg          dram_rd_rsp_valid,
    output reg  [2:0]   dram_rd_rsp_mid,
    output reg  [1:0]   dram_rd_rsp_tag,
    output reg  [511:0] dram_rd_rsp_data,
    output wire         dram_rd_rsp_error,
    output reg          dram_wr_rsp_valid
);
    reg [511:0] lines [0:63];
    reg         busy;
    reg         was_write;
    reg [2:0]   mid_q;
    reg [1:0]   tag_q;
    reg [511:0] data_q;

    assign dram_req_ready    = ~busy & ~dram_rd_rsp_valid & ~dram_wr_rsp_valid;
    assign dram_rd_rsp_error = 1'b0;

    always @(posedge dram_clk or negedge dram_rst_n) begin
        if (!dram_rst_n) begin
            busy <= 1'b0;
            dram_rd_rsp_valid <= 1'b0;
            dram_wr_rsp_valid <= 1'b0;
            dram_rd_rsp_mid <= 3'd0;
            dram_rd_rsp_tag <= 2'd0;
            dram_rd_rsp_data <= 512'd0;
        end else begin
            dram_wr_rsp_valid <= 1'b0;
            if (dram_rd_rsp_valid && dram_rd_rsp_ready) dram_rd_rsp_valid <= 1'b0;
            if (dram_req_valid && dram_req_ready) begin
                busy <= 1'b1;
                was_write <= dram_req_write;
                mid_q <= dram_req_mid;
                tag_q <= dram_req_tag;
                if (dram_req_write) lines[dram_req_addr[5:0]] <= dram_req_wdata;
                else                data_q <= lines[dram_req_addr[5:0]];
            end else if (busy) begin
                busy <= 1'b0;
                if (was_write) begin
                    dram_wr_rsp_valid <= 1'b1;
                end else begin
                    dram_rd_rsp_valid <= 1'b1;
                    dram_rd_rsp_mid <= mid_q;
                    dram_rd_rsp_tag <= tag_q;
                    dram_rd_rsp_data <= data_q;
                end
            end
        end
    end
endmodule
