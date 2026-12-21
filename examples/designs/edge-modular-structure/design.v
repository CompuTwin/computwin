// Exact configured structural source: examples/edge/edge_modular_90kw.structure.yaml
module design #(parameter ROWS=2);
    rt_structural_small_dc_datacenter #(.ROWS(ROWS),.RACKS(6),.LEAF_PORTS(24),
        .SPINE_PORTS(32),.UPLINKS(12),.PANEL_POSITIONS(24),
        .TRUNK_MM(7000),.UPLINK_MM(30000)) DC();
endmodule
