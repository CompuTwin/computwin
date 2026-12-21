// SPDX-License-Identifier: MIT
// AXI4-Lite adapter with independent AW/W capture and held B/R responses.
module mesh_axi #(parameter NX=16,NY=16)(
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
    reg aw_full,w_full,ar_full;
    reg [15:0] awaddr,araddr;
    reg [31:0] wdata; reg [3:0] wstrb;
    reg [1:0] state; reg last_write;
    reg h_valid,h_write; reg [15:0] h_addr; reg [31:0] h_wdata; reg [3:0] h_wstrb;
    wire h_ready; wire [31:0] h_rdata; wire done_irq;
    assign s_axi_control_awready=ap_rst_n && !aw_full;
    assign s_axi_control_wready=ap_rst_n && !w_full;
    assign s_axi_control_arready=ap_rst_n && !ar_full;
    assign s_axi_control_bresp=0; assign s_axi_control_rresp=0;
    // Host polls status; this first version does not enable XRT interrupt delivery.
    assign interrupt=0;
    mesh_soc #(.NX(NX),.NY(NY)) soc(
        .clk(ap_clk), .resetn(ap_rst_n), .h_valid(h_valid), .h_write(h_write),
        .h_addr(h_addr), .h_wdata(h_wdata), .h_wstrb(h_wstrb),
        .h_ready(h_ready), .h_rdata(h_rdata), .done_irq(done_irq));
    wire can_write=aw_full && w_full && !s_axi_control_bvalid;
    wire can_read=ar_full && !s_axi_control_rvalid;
    always @(posedge ap_clk) begin
        if(!ap_rst_n) begin
            aw_full<=0;w_full<=0;ar_full<=0;state<=0;last_write<=0;
            s_axi_control_bvalid<=0;s_axi_control_rvalid<=0;s_axi_control_rdata<=0;
            h_valid<=0;h_write<=0;h_addr<=0;h_wdata<=0;h_wstrb<=0;
            awaddr<=0;araddr<=0;wdata<=0;wstrb<=0;
        end else begin
            if(s_axi_control_awvalid && s_axi_control_awready)begin aw_full<=1;awaddr<=s_axi_control_awaddr;end
            if(s_axi_control_wvalid && s_axi_control_wready)begin w_full<=1;wdata<=s_axi_control_wdata;wstrb<=s_axi_control_wstrb;end
            if(s_axi_control_arvalid && s_axi_control_arready)begin ar_full<=1;araddr<=s_axi_control_araddr;end
            if(s_axi_control_bvalid && s_axi_control_bready)s_axi_control_bvalid<=0;
            if(s_axi_control_rvalid && s_axi_control_rready)s_axi_control_rvalid<=0;
            case(state)
            0: if(can_write && (!can_read || !last_write))begin
                h_valid<=1;h_write<=1;h_addr<=awaddr;h_wdata<=wdata;h_wstrb<=wstrb;
                aw_full<=0;w_full<=0;last_write<=1;state<=1;
            end else if(can_read)begin
                h_valid<=1;h_write<=0;h_addr<=araddr;h_wdata<=0;h_wstrb<=0;
                ar_full<=0;last_write<=0;state<=1;
            end
            1: if(h_ready)begin
                h_valid<=0;
                if(h_write)s_axi_control_bvalid<=1;
                else begin s_axi_control_rvalid<=1;s_axi_control_rdata<=h_rdata;end
                state<=2;
            end
            2: state<=0;
            endcase
        end
    end
endmodule
