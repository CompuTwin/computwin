// Exact configured structural source: examples/enterprise/enterprise_240kw.structure.yaml
module design #(parameter ROWS=2);
    rt_structural_small_dc_datacenter #(.ROWS(ROWS),.RACKS(10),.LEAF_PORTS(64),
        .SPINE_PORTS(64),.UPLINKS(32),.PANEL_POSITIONS(64),
        .TRUNK_MM(2000),.UPLINK_MM(60000)) DC();
endmodule
