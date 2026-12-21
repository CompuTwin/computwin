// A composite switch tray (RT-ARCH-1003): one switch of two network_asic chips that exports each
// chip's host port and owns the internal link between the chips. Host a reaches host b only
// through the link in the hardware; the graph lowers the tray as one crossbar.
(* blackbox, rt_spec = "composite.host.v1" *)
module host(inout wire nic); endmodule
(* blackbox, rt_spec = "composite.lead.v1" *)
module lead(inout wire a, b); endmodule
(* blackbox, rt_spec = "composite.chip.v1" *)
module chip(inout wire port, inout wire peer); endmodule
(* blackbox, rt_spec = "composite.link.v1" *)
module chip_link(inout wire a, b); endmodule

(* rt_spec = "composite.tray.v1" *)
module tray(inout wire [1:0] port);
    wire peer0, peer1;
    chip h0(.port(port[0]), .peer(peer0));
    chip h1(.port(port[1]), .peer(peer1));
    chip_link link(.a(peer0), .b(peer1));
endmodule

module design;
    wire a_end, b_end;
    wire [1:0] tray_port;
    host a(.nic(a_end));
    host b(.nic(b_end));
    tray t(.port(tray_port));
    lead lead_a(.a(a_end), .b(tray_port[0]));
    lead lead_b(.a(b_end), .b(tray_port[1]));
endmodule
