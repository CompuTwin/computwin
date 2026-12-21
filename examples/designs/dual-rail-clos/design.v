// The nano-datacenter: 64 XIAO ESP32S3 nodes on two independent 8x8 UART Clos
// planes of Cmod A7 switches, in two facing rows of desk-scale racks:
//
//   row 0:  L0  L1  L2  L3  spine A
//           ----- aisle (trunks cross under it) -----
//   row 1:  L4  L5  L6  L7  spine B
//
// Each leaf rack holds 8 compute trays and the leaf A and leaf B switch trays
// (top-of-rack). Each leaf sends one 8-link trunk under the floor to its
// plane's spine rack, where a shuffle board fans the trunks out to the 8
// spines. Each spine contains a microSD card; spine 0 port 15 of each plane is
// the management port. The management host stands beside the racks.
// Derived from the XIAO cluster model of the esp32_cube project (xiao-cluster/computwin), without
// its Pico 2 variant, firmware and viewer scripts; the specifications keep their recorded
// provenance. It is the dual-rail fixture of the plane contract design (RT-ARCH-742).
//
// OPEN=1 leaves leg 0 of leaf 0's plane A trunk unconnected at the spine end (a missing link the
// wiring rules of constraints-wiring.tcl report as wiring_missing; RT-ARCH-812).
// MANAGEMENT=0 leaves the host out. CROSSED=1 swaps leg 0 of leaf 0's plane A and plane B trunks
// at the shuffle board: each lands on spine 0 of the other plane's row, so a spine is reached
// from both planes (the miswire the plane contracts exist to catch).
module design #(parameter MANAGEMENT=1, parameter CROSSED=0, parameter OPEN=0);
    wire [1:0] management;
    px_hall #(.CROSSED(CROSSED), .OPEN(OPEN)) hall(.management(management));
    generate if (MANAGEMENT != 0) begin : services
        wire host_a, host_b;
        px_management_host host(.uart_a(host_a), .uart_b(host_b));
        px_usb_uart_cable #(.LENGTH_MM(500)) lead_a(.a(host_a), .b(management[0]));
        px_usb_uart_cable #(.LENGTH_MM(500)) lead_b(.a(host_b), .b(management[1]));
    end endgenerate
endmodule

// One row: 4 leaf racks (leaves 4r to 4r+3) and the spine rack of plane r.
module px_row(inout wire [31:0] uplink_a, uplink_b, inout wire [63:0] landing, inout wire management);
    genvar k;
    generate for (k = 0; k < 4; k = k + 1) begin : leaf_racks
        px_leaf_rack rack(.uplink_a(uplink_a[8*k +: 8]), .uplink_b(uplink_b[8*k +: 8]));
    end endgenerate
    px_spine_rack spine_rack(.landing(landing), .management(management));
endmodule

// Both rows and the under-floor trunks. Leaf l is rack l%4 of row l/4. Leaf
// l port 8+s reaches spine s port l of the same plane through leaf l's trunk.
module px_hall #(parameter CROSSED=0, parameter OPEN=0)(inout wire [1:0] management);
    localparam PITCH_MM = 100;  // rack-to-rack spacing along a row
    localparam AISLE_MM = 200;  // extra length to cross to the other row
    localparam DROP_MM = 200;   // down out of one rack, up into the other, slack
    wire [127:0] up, landing;   // index 64p + 8l + s
    genvar r, p, l, s;
    generate
        for (r = 0; r < 2; r = r + 1) begin : rows
            px_row row(.uplink_a(up[32*r +: 32]), .uplink_b(up[64 + 32*r +: 32]),
                       .landing(landing[64*r +: 64]), .management(management[r]));
        end
        for (p = 0; p < 2; p = p + 1) begin : planes
            for (l = 0; l < 8; l = l + 1) begin : trunks
                localparam SPAN = 4 - l % 4;  // racks between leaf and spine rack
                localparam CROSS = l / 4 != p ? AISLE_MM : 0;
                wire [7:0] spine_ends;  // where leg s of this trunk lands
                for (s = 0; s < 8; s = s + 1) begin : legs
                    if (OPEN != 0 && p == 0 && l == 0 && s == 0) begin : open
                        wire stub;  // the trunk leg ends here, on no spine port
                        assign spine_ends[s] = stub;
                    end else if (CROSSED != 0 && l == 0 && s == 0) begin : crossed
                        assign spine_ends[s] = landing[64*(1-p) + 8*l + s];
                    end else begin : straight
                        assign spine_ends[s] = landing[64*p + 8*l + s];
                    end
                end
                px_leaf_trunk #(.LENGTH_MM(SPAN*PITCH_MM + CROSS + DROP_MM)) trunk(
                    .a(up[64*p + 8*l +: 8]), .b(spine_ends));
            end
        end
    endgenerate
endmodule
