// Site-to-die-fursoy reference design (RT-ARCH-799): the site-to-die design with the Fursoy
// Slice-1 RISC-V CPU as the die. One site, one hall, one row, two racks. Each rack holds a
// top-of-rack switch, a PDU and two compute nodes. A node is a chassis (PSU plus one board); a
// board carries one package; a package carries two dies, the CPU die (rtl/fs_chip.v, around the
// unchanged upstream SoC in vendor/fursoy-cpu) and a DRAM die (rtl/fs_dram.v), joined by a
// 1093-bit die-to-die link (package.v). One management host reaches every board over USB.
//
// Everything above the package is the site-to-die design: the same racks, switch, PDU, power
// path, recovery path and fiber signal path, with the same specifications. The die has no
// receive pin for its UART, so the signal path ends at the die's external interrupt pin.
// Paths: signal die uart_tx -> ball -> trace -> coupling cap -> trace -> cage -> fiber -> switch,
// and the far node's cage -> trace -> cap -> trace -> ball -> die ext_irq;
// power feed -> UPS -> PDU -> PSU -> bus bar -> 12 V board input -> PMIC -> core rail to
// the CPU die and DRAM rail to the DRAM die;
// recovery management host -> USB -> board bridge -> JTAG trace -> die.

// ---- Power equipment: ordinary modules with power terminals ----
(* blackbox, rt_spec = "gira.schuko-16a.v1" *)
module st_feed(output wire out); endmodule
(* blackbox, rt_spec = "eaton.9px3000irt2u.v1" *)
module st_ups(input wire feed, output wire out0, out1, out2, out3, out4, out5, out6, out7, out8, out9); endmodule
(* blackbox, rt_spec = "eaton.eswh28.v1" *)
module st_pdu(input wire feed, output wire out0, out1, out2, out3, out4, out5, out6, out7); endmodule
(* blackbox, rt_spec = "supermicro.pws-802a-1r.v1" *)
module st_psu(input wire ac, output wire dc); endmodule
(* blackbox, rt_spec = "site-to-die-fursoy.pmic.v1" *)
module st_pmic(input wire vin, output wire vout_core, vout_dram); endmodule

// ---- Two-port connection modules: the same shape at every scale ----
(* blackbox, rt_spec = "schurter.6007-0214.v1" *)
module st_cord #(parameter LENGTH_MM = 2000)(inout wire a, b); endmodule
(* blackbox, rt_spec = "schurter.3-100-363.v1" *)
module st_cord_c19 #(parameter LENGTH_MM = 3000)(inout wire a, b); endmodule
(* blackbox, rt_spec = "schurter.6051-2043.v1" *)
module st_cord_utility #(parameter LENGTH_MM = 2000)(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.fiber.v1" *)
module st_fiber #(parameter LENGTH_MM = 2000)(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.usb-cable.v1" *)
module st_usb_cable #(parameter LENGTH_MM = 2000)(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.busbar.v1" *)
module st_busbar(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.rail.v1" *)
module st_rail(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.trace-signal.v1" *)
module st_trace_signal #(parameter TRACE_MM = 25)(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.trace-control.v1" *)
module st_trace_control(inout wire a, b); endmodule
(* blackbox, rt_spec = "site-to-die.trace-jtag.v1" *)
module st_trace_jtag(inout wire a, b); endmodule

// ---- Devices ----
(* blackbox, rt_spec = "site-to-die.tor.v1" *)
module st_tor(inout wire [2:0] p, input wire ac); endmodule
(* blackbox, rt_spec = "site-to-die.usb-hub.v1" *)
module st_usb_hub(inout wire [3:0] usb); endmodule
// The management host: a computer that does not forward by itself; its USB hub does.
(* rt_spec = "site-to-die.mgmt.v1" *)
module st_mgmt(inout wire [3:0] usb);
    st_usb_hub hub(.usb(usb));
endmodule
(* blackbox, rt_spec = "site-to-die.cage.v1" *)
module st_cage(inout wire [1:0] host, inout wire face); endmodule
// AC coupling capacitors: a small panel, a pass-through with a wiring map.
(* blackbox, rt_spec = "site-to-die.cap.v1" *)
module st_cap(inout wire [1:0] chip, inout wire [1:0] line); endmodule
// USB device port, JTAG master, clock and reset for the die.
(* blackbox, rt_spec = "site-to-die.bridge.v1" *)
module st_bridge(inout wire usb, clk, rst_n, tck, tms, tdi, tdo); endmodule

// ---- Package: see package.v (two dies and the die-to-die link) ----

// ---- Board: owns the traces between the devices it carries ----
(* rt_spec = "site-to-die-fursoy.board.v1" *)
module st_board(input wire p12v, inout wire nic, inout wire usb);
    wire core_rail, dram_rail, clk, rst_n, tck, tms, tdi, tdo;
    wire ball_clk, ball_rst_n, ball_tck, ball_tms, ball_tdi, ball_tdo, ball_vdd, ball_vddq;
    wire ball_uart_tx, ball_ext_irq;
    wire [1:0] cap_chip, cap_line, cage_host;
    st_pmic pmic(.vin(p12v), .vout_core(core_rail), .vout_dram(dram_rail));
    st_rail core_supply(.a(core_rail), .b(ball_vdd));
    st_rail dram_supply(.a(dram_rail), .b(ball_vddq));
    st_bridge bridge(.usb(usb), .clk(clk), .rst_n(rst_n), .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo));
    st_trace_control clk_trace(.a(clk), .b(ball_clk));
    st_trace_control rst_trace(.a(rst_n), .b(ball_rst_n));
    st_trace_jtag tck_trace(.a(tck), .b(ball_tck));
    st_trace_jtag tms_trace(.a(tms), .b(ball_tms));
    st_trace_jtag tdi_trace(.a(tdi), .b(ball_tdi));
    st_trace_jtag tdo_trace(.a(tdo), .b(ball_tdo));
    fs_package pkg(.clk(ball_clk), .rst_n(ball_rst_n), .ext_irq(ball_ext_irq), .uart_tx(ball_uart_tx),
                   .tck(ball_tck), .tms(ball_tms), .tdi(ball_tdi), .tdo(ball_tdo),
                   .vdd(ball_vdd), .vddq(ball_vddq));
    st_trace_signal tx_to_cap(.a(ball_uart_tx), .b(cap_chip[0]));
    st_trace_signal rx_to_cap(.a(ball_ext_irq), .b(cap_chip[1]));
    st_cap coupling(.chip(cap_chip), .line(cap_line));
    st_trace_signal tx_to_cage(.a(cap_line[0]), .b(cage_host[0]));
    st_trace_signal rx_to_cage(.a(cap_line[1]), .b(cage_host[1]));
    st_cage cage(.host(cage_host), .face(nic));
endmodule

// ---- Node: a chassis with its PSU and one board ----
(* rt_spec = "site-to-die.node.v1" *)
module st_node(input wire ac, inout wire nic, inout wire usb);
    wire dc, p12v;
    st_psu psu(.ac(ac), .dc(dc));
    st_board board(.p12v(p12v), .nic(nic), .usb(usb));
    st_busbar psu_to_board(.a(dc), .b(p12v));
endmodule

// ---- Rack: switch, PDU and two nodes; cords and fiber stay in the rack ----
(* rt_spec = "site-to-die.rack.v1" *)
module st_rack(input wire ac, inout wire uplink, inout wire [1:0] usb);
    wire [2:0] pdu_out, p;
    wire tor_ac;
    st_pdu pdu(.feed(ac), .out0(pdu_out[0]), .out1(pdu_out[1]), .out2(pdu_out[2]));
    st_tor tor(.p(p), .ac(tor_ac));
    st_cord tor_cord(.a(pdu_out[2]), .b(tor_ac));
    assign uplink = p[2];
    genvar n;
    for (n = 0; n < 2; n = n + 1) begin : nodes
        wire node_ac, node_nic;
        st_node node(.ac(node_ac), .nic(node_nic), .usb(usb[n]));
        st_cord node_cord(.a(pdu_out[n]), .b(node_ac));
        st_fiber #(.LENGTH_MM(1500)) nic_to_tor(.a(node_nic), .b(p[n]));
    end
endmodule

(* rt_spec = "site-to-die.row.v1" *)
module st_row(input wire [1:0] ac, inout wire [3:0] usb);
    wire [1:0] uplink;
    genvar r;
    for (r = 0; r < 2; r = r + 1) begin : racks
        st_rack rack(.ac(ac[r]), .uplink(uplink[r]), .usb(usb[2*r +: 2]));
    end
    st_fiber #(.LENGTH_MM(6000)) rack_to_rack(.a(uplink[0]), .b(uplink[1]));
endmodule

(* rt_spec = "site-to-die.hall.v1" *)
module st_hall(input wire [1:0] ac);
    wire [1:0] row_ac;
    wire [3:0] row_usb, mgmt_usb;
    st_row row(.ac(row_ac), .usb(row_usb));
    st_mgmt mgmt(.usb(mgmt_usb));
    genvar i;
    for (i = 0; i < 2; i = i + 1) begin : feeds
        st_cord_c19 #(.LENGTH_MM(3000)) ups_to_pdu(.a(ac[i]), .b(row_ac[i]));
    end
    for (i = 0; i < 4; i = i + 1) begin : recovery
        st_usb_cable #(.LENGTH_MM(3000)) usb_cable(.a(mgmt_usb[i]), .b(row_usb[i]));
    end
endmodule

(* rt_spec = "site-to-die.site.v1" *)
module st_site;
    wire feed_out, ups_feed;
    wire [1:0] ups_out;
    st_feed feed(.out(feed_out));
    st_cord_utility #(.LENGTH_MM(2000)) utility(.a(feed_out), .b(ups_feed));
    st_ups ups(.feed(ups_feed), .out0(ups_out[0]), .out1(ups_out[1]));
    st_hall hall(.ac(ups_out));
endmodule

module design;
    st_site SITE();
endmodule
