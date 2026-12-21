// Resolved translation of getting-started/01-minimal-leaf-spine.intent.yaml.
// The existing RackTwin solver selects 2 leaves, 1 spine, and 4 uplinks/leaf.
// This example composes that result; it does not implement a Clos solver.
module minimal_leaf_spine;
    minimal_datacenter DC();
endmodule

(* rt_kind = "datacenter" *) module minimal_datacenter;
    minimal_hall HALL();
endmodule

(* rt_kind = "hall" *) module minimal_hall;
    wire [3:0] row0_uplinks, row1_uplinks;
    wire [15:0] spine_ports;
    compute_row ROW_0(.uplinks(row0_uplinks));
    compute_row ROW_1(.uplinks(row1_uplinks));
    spine_row SPINE_ROW(.ports(spine_ports));

    rt_leaf_spine_links #(.LEAVES(2), .SPINES(1), .LINKS_PER_PAIR(4),
                         .LENGTH_MM(8000)) uplink_cables(
        .leaf_ports({row1_uplinks, row0_uplinks}), .spine_ports(spine_ports[7:0])
    );
endmodule

(* rt_kind = "row" *) module compute_row(inout wire [3:0] uplinks);
    wire [3:0] compute_ports;
    wire [15:0] leaf_ports;
    compute_rack #(.NODES(4)) RACK_0(.nic(compute_ports));
    leaf_rack LEAF_RACK_0(.ports(leaf_ports));
    assign uplinks = leaf_ports[11:8];

    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin : downlink_cables
        rt_fiber #(.LENGTH_MM(2000)) cable(.a(compute_ports[i]), .b(leaf_ports[i]));
    end endgenerate
endmodule

(* rt_kind = "rack" *)
module compute_rack #(parameter NODES = 4) (inout wire [NODES-1:0] nic);
    genvar i;
    generate for (i = 0; i < NODES; i = i + 1) begin : nodes
        // Generate scope is HDL identity; attributes retain the native node ID.
        (* rt_name_prefix = "node", rt_index = i *)
        rt_compute #(.HEIGHT_U(2)) node(.nic(nic[i]));
    end endgenerate
endmodule

(* rt_kind = "rack" *) module leaf_rack(inout wire [15:0] ports);
    (* rt_tier = "leaf" *) rt_switch #(.PORTS(16)) leaf(.p(ports));
endmodule

(* rt_kind = "row" *) module spine_row(inout wire [15:0] ports);
    spine_rack SPINE_RACK_0(.ports(ports));
endmodule

(* rt_kind = "rack" *) module spine_rack(inout wire [15:0] ports);
    (* rt_tier = "spine" *) rt_switch #(.PORTS(16)) spine(.p(ports));
endmodule
