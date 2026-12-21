// The die of the site-to-die reference design: a small counter core.
//
// It counts pulses seen on `rx` and sends the low byte of the count out of
// `tx` as one framed byte whenever the count changes: a start bit (0), eight
// data bits least significant first, a stop bit (1), one bit every CLKS_PER_BIT
// clocks. `tck`/`tms`/`tdi`/`tdo` are a bypass-only test port: `tdo` repeats
// `tdi` one `tck` later. `vdd` is the core supply pin; no logic reads it, it is
// a port only so the model can bind the core rail to the die.
//
// This is a toy for the model, not a product: the framing is not Ethernet and
// the numbers are not a vendor's. Simulate it with any Verilog simulator; the
// model reads only its ports.
(* blackbox, rt_spec = "site-to-die.core.v1" *)
module st_core #(parameter CLKS_PER_BIT = 16) (
    input  wire clk,
    input  wire rst_n,
    input  wire rx,
    output reg  tx,
    input  wire tck,
    input  wire tms,
    input  wire tdi,
    output reg  tdo,
    input  wire vdd
);
    reg        rx_q, rx_qq;
    reg [15:0] count;           // rx pulses seen
    reg [15:0] sent;            // the count last framed out
    reg [9:0]  frame;           // {stop, data[7:0], start}, shifted out low bit first
    reg [3:0]  bits_left;       // 0 when idle
    reg [7:0]  clk_div;

    wire rx_pulse = rx_q & ~rx_qq;

    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin
            rx_q <= 1'b0;
            rx_qq <= 1'b0;
            count <= 16'd0;
            sent <= 16'd0;
            frame <= 10'h3ff;
            bits_left <= 4'd0;
            clk_div <= 8'd0;
            tx <= 1'b1;
        end else begin
            rx_q <= rx;
            rx_qq <= rx_q;
            if (rx_pulse) count <= count + 16'd1;
            if (bits_left == 4'd0) begin
                tx <= 1'b1;
                if (count != sent) begin
                    sent <= count;
                    frame <= {1'b1, count[7:0], 1'b0};
                    bits_left <= 4'd10;
                    clk_div <= 8'd0;
                    tx <= 1'b0;
                end
            end else if (clk_div == CLKS_PER_BIT - 1) begin
                clk_div <= 8'd0;
                frame <= {1'b1, frame[9:1]};
                tx <= (bits_left == 4'd1) ? 1'b1 : frame[1];
                bits_left <= bits_left - 4'd1;
            end else begin
                clk_div <= clk_div + 8'd1;
            end
        end
    end

    always @(posedge tck) tdo <= tdi;
endmodule
