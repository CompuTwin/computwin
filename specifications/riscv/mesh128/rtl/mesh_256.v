// SPDX-License-Identifier: MIT
module mesh_256(
    input wire ap_clk, ap_rst_n,
    input wire [15:0] s_axi_control_awaddr,
    input wire s_axi_control_awvalid, output wire s_axi_control_awready,
    input wire [31:0] s_axi_control_wdata, input wire [3:0] s_axi_control_wstrb,
    input wire s_axi_control_wvalid, output wire s_axi_control_wready,
    output wire [1:0] s_axi_control_bresp, output reg s_axi_control_bvalid,
    input wire s_axi_control_bready,
    input wire [15:0] s_axi_control_araddr,
    input wire s_axi_control_arvalid, output wire s_axi_control_arready,
    output reg [31:0] s_axi_control_rdata, output wire [1:0] s_axi_control_rresp,
    output reg s_axi_control_rvalid, input wire s_axi_control_rready,
    output wire interrupt
);
    mesh_axi #(.NX(16),.NY(16)) impl(
        .ap_clk(ap_clk),
        .ap_rst_n(ap_rst_n),
        .s_axi_control_awaddr(s_axi_control_awaddr),
        .s_axi_control_awvalid(s_axi_control_awvalid),
        .s_axi_control_awready(s_axi_control_awready),
        .s_axi_control_wdata(s_axi_control_wdata),
        .s_axi_control_wstrb(s_axi_control_wstrb),
        .s_axi_control_wvalid(s_axi_control_wvalid),
        .s_axi_control_wready(s_axi_control_wready),
        .s_axi_control_bresp(s_axi_control_bresp),
        .s_axi_control_bvalid(s_axi_control_bvalid),
        .s_axi_control_bready(s_axi_control_bready),
        .s_axi_control_araddr(s_axi_control_araddr),
        .s_axi_control_arvalid(s_axi_control_arvalid),
        .s_axi_control_arready(s_axi_control_arready),
        .s_axi_control_rdata(s_axi_control_rdata),
        .s_axi_control_rresp(s_axi_control_rresp),
        .s_axi_control_rvalid(s_axi_control_rvalid),
        .s_axi_control_rready(s_axi_control_rready),
        .interrupt(interrupt)
    );
endmodule
