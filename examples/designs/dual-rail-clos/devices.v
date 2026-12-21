// Cmod A7 switches and the rack compositions built from them, bound to
// specifications.json. Parts shared with the Pico 2 switch variant
// (devices-pico.v) are in parts.v. These are inventory and connectivity, not
// behavioral RTL; the switch RTL is
// connection-cube/software/clos-router/rtl/clos_switch_lean.v.

// Switch tray: a Cmod A7-35T. Same board and bitstream for leaf and spine,
// with no straps (the fabric manager assigns the role); CompuTwin fixes the switch tier per specification, so
// each role has its own specification. down = ports 0-7, up = ports 8-15.
// Leaf: down to its 8 compute trays, up is the trunk header to the spines.
// Spine: down receives one trunk leg per leaf, up is external, and the
// microSD card on Pmod JA is part of the switch (COMPUTWIN-NOTES.md).
(* blackbox, rt_spec="parallac.cmod-a7-35t-clos-leaf.v1" *)
module px_cmod_leaf(inout wire [7:0] down, up); endmodule
(* blackbox, rt_spec="parallac.cmod-a7-35t-clos-spine.v1" *)
module px_cmod_spine(inout wire [7:0] down, up); endmodule

// 8-link trunk from a leaf's header (a) to port l of each spine (b). The
// build routes it through a shuffle board and spine leads; CompuTwin has no
// copper panel, so the model folds those into the trunk's legs.
(* blackbox, rt_spec="parallac.leaf-trunk.v1" *)
module px_leaf_trunk #(parameter LENGTH_MM=2000)(inout wire [7:0] a, b); endmodule

// Leaf rack: leaf A and leaf B switch trays and 8 compute trays. Tray k is
// node 8r+k on leaf port k of both leaves.
(* rt_spec="parallac.leaf-rack.v1" *)
module px_leaf_rack(inout wire [7:0] uplink_a, uplink_b);
    wire [7:0] down_a, down_b, node_a, node_b;
    px_cmod_leaf leaf_a(.down(down_a), .up(uplink_a));
    px_cmod_leaf leaf_b(.down(down_b), .up(uplink_b));
    genvar k;
    generate for (k = 0; k < 8; k = k + 1) begin : trays
        px_xiao node(.uart_a(node_a[k]), .uart_b(node_b[k]));
        px_tray_lead lead_a(.a(node_a[k]), .b(down_a[k]));
        px_tray_lead lead_b(.a(node_b[k]), .b(down_b[k]));
    end endgenerate
endmodule

// Spine rack, one per plane: 8 spine switch trays (and the shuffle board,
// folded into the trunks). landing[8l+s] is spine s port l, where leg s of
// leaf l's trunk lands. Spine 0 port 15 is the management port.
(* rt_spec="parallac.spine-rack.v1" *)
module px_spine_rack(inout wire [63:0] landing, inout wire management);
    wire [63:0] external;
    genvar s, l;
    generate for (s = 0; s < 8; s = s + 1) begin : spines
        wire [7:0] down;
        px_cmod_spine spine(.down(down), .up(external[8*s +: 8]));
        for (l = 0; l < 8; l = l + 1) begin : ports
            assign down[l] = landing[8*l + s];
        end
    end endgenerate
    assign management = external[7];
endmodule
