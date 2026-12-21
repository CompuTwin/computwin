// Pico 2 switch variant (../pico2-switch/README.md): every switch tray holds
// two Raspberry Pi Pico 2 boards (halves h0 and h1, 8 UART ports each) joined
// by an internal synchronous link on the tray carrier. Same racks, trunks and
// port numbering as the Cmod A7 model (devices.v); shared parts are in
// parts.v. Inventory and connectivity only; the firmware is not written.

// Leaf half h: down = local ports 0-3 to nodes 4h..4h+3, up = local ports 4-7
// to spines 4h..4h+3 (its 4 links of the trunk header).
(* blackbox, rt_spec="parallac.pico2-switch-leaf-half.v1" *)
module px_pico_leaf_half(inout wire [3:0] down, up, inout wire peer); endmodule

// Spine half 0: the 8 leaf-facing ports. Leaf-to-leaf transit stays on it.
(* blackbox, rt_spec="parallac.pico2-switch-spine-down-half.v1" *)
module px_pico_spine_down_half(inout wire [7:0] down, inout wire peer); endmodule

// Spine half 1: the 8 external ports (spine ports 8-15) and the microSD card.
(* blackbox, rt_spec="parallac.pico2-switch-spine-external-half.v1" *)
module px_pico_spine_external_half(inout wire [7:0] up, inout wire peer); endmodule

// Internal link between the halves: carrier traces, modeled as a short cable.
(* blackbox, rt_spec="parallac.pico2-internal-link.v1" *)
module px_pico_link #(parameter LENGTH_MM=30)(inout wire a, b); endmodule

// One 34-conductor trunk per leaf, as in devices.v, but its header is split
// between the two halves (links 0-3 to h0, 4-7 to h1). A CompuTwin cable
// assembly must start from one lane group on one device, so the trunk is
// modeled as two 4-link halves, lo and hi (COMPUTWIN-NOTES.md note 27).
(* blackbox, rt_spec="parallac.leaf-trunk-half.v1" *)
module px_leaf_trunk_half #(parameter LENGTH_MM=2000)(inout wire [3:0] a, b); endmodule

module px_leaf_trunk #(parameter LENGTH_MM=2000)(inout wire [7:0] a, b);
    px_leaf_trunk_half #(.LENGTH_MM(LENGTH_MM)) lo(.a(a[3:0]), .b(b[3:0]));
    px_leaf_trunk_half #(.LENGTH_MM(LENGTH_MM)) hi(.a(a[7:4]), .b(b[7:4]));
endmodule

// Leaf switch tray: switch port k (0-7) is node k, port 8+s is spine s.
module px_pico_leaf_tray(inout wire [7:0] down, up);
    wire peer0, peer1;
    px_pico_leaf_half h0(.down(down[3:0]), .up(up[3:0]), .peer(peer0));
    px_pico_leaf_half h1(.down(down[7:4]), .up(up[7:4]), .peer(peer1));
    px_pico_link link(.a(peer0), .b(peer1));
endmodule

// Spine switch tray: ports 0-7 (leaves) on h0, ports 8-15 (external) on h1.
module px_pico_spine_tray(inout wire [7:0] down, up);
    wire peer0, peer1;
    px_pico_spine_down_half h0(.down(down), .peer(peer0));
    px_pico_spine_external_half h1(.up(up), .peer(peer1));
    px_pico_link link(.a(peer0), .b(peer1));
endmodule

// Leaf rack: leaf A and leaf B switch trays and 8 compute trays.
(* rt_spec="parallac.leaf-rack-pico2.v1" *)
module px_leaf_rack(inout wire [7:0] uplink_a, uplink_b);
    wire [7:0] down_a, down_b, node_a, node_b;
    px_pico_leaf_tray leaf_a(.down(down_a), .up(uplink_a));
    px_pico_leaf_tray leaf_b(.down(down_b), .up(uplink_b));
    genvar k;
    generate for (k = 0; k < 8; k = k + 1) begin : trays
        px_xiao node(.uart_a(node_a[k]), .uart_b(node_b[k]));
        px_tray_lead lead_a(.a(node_a[k]), .b(down_a[k]));
        px_tray_lead lead_b(.a(node_b[k]), .b(down_b[k]));
    end endgenerate
endmodule

// Spine rack, one per plane. landing[8l+s] is spine s port l; spine 0 port 15
// (half 1, local port 7) is the management port.
(* rt_spec="parallac.spine-rack-pico2.v1" *)
module px_spine_rack(inout wire [63:0] landing, inout wire management);
    wire [63:0] external;
    genvar s, l;
    generate for (s = 0; s < 8; s = s + 1) begin : spines
        wire [7:0] down;
        px_pico_spine_tray spine(.down(down), .up(external[8*s +: 8]));
        for (l = 0; l < 8; l = l + 1) begin : ports
            assign down[l] = landing[8*l + s];
        end
    end endgenerate
    assign management = external[7];
endmodule
