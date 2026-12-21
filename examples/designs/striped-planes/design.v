// Striped planes (RT-ARCH-742 fixture F2): every endpoint reaches all PLANES planes over the
// PLANES lanes of one breakout cable assembly, and each plane has its own switch. Lane i of every
// endpoint's breakout is plane i. The specifications bind the breakout, the node and the racks to
// 8 lanes, so PLANES is 8 here; the generate loops are written for any PLANES.
//
// Cases (each is the base fixture with one change):
//   SHARED_CHASSIS=1  all plane switches sit in one chassis rack that every plane claims.
//   SWAP_LANES=1      lanes 1 and 2 of endpoint 0 land on each other's plane switch.
//   DEAD_STRIPES=n    lanes 0 to n-1 of endpoint 0 land on a stub switch of their own instead of
//                     the plane switch: endpoint 0 loses its uplink in n stripes, so it is
//                     connected to every other endpoint in PLANES-n planes only.
module design #(parameter PLANES=8, parameter SWAP_LANES=0, parameter SHARED_CHASSIS=0,
                parameter DEAD_STRIPES=0);
    localparam NODES = 8;
    wire [PLANES*NODES-1:0] landing;  // landing[NODES*i + k] is port k of the plane i switch
    genvar i, k;
    generate
        if (SHARED_CHASSIS != 0) begin : shared
            sf_chassis #(.PLANES(PLANES)) chassis(.ports(landing));
        end else begin : separate
            for (i = 0; i < PLANES; i = i + 1) begin : planes
                sf_plane_rack rack(.ports(landing[NODES*i +: NODES]));
            end
        end
        for (k = 0; k < NODES; k = k + 1) begin : nodes
            wire [PLANES-1:0] nic, far;
            sf_node node(.nic(nic));
            sf_breakout #(.LENGTH_MM(500)) breakout(.a(nic), .b(far));
            for (i = 0; i < PLANES; i = i + 1) begin : lanes
                if (SWAP_LANES != 0 && k == 0 && i == 1) begin : swapped_1
                    assign far[i] = landing[NODES*2 + k];
                end else if (SWAP_LANES != 0 && k == 0 && i == 2) begin : swapped_2
                    assign far[i] = landing[NODES*1 + k];
                end else if (k == 0 && i < DEAD_STRIPES) begin : dead
                    wire [7:0] stub_ports;
                    sf_plane_rack stub(.ports(stub_ports));
                    assign far[i] = stub_ports[0];
                end else begin : straight
                    assign far[i] = landing[NODES*i + k];
                end
            end
        end
    endgenerate
endmodule

(* blackbox, rt_spec="parallac.striped-node.v1" *)
module sf_node(inout wire [7:0] nic); endmodule

// One 8-lane breakout assembly per endpoint: common end a on the endpoint, leg i (b[i]) to plane i.
(* blackbox, rt_spec="parallac.leaf-trunk.v1" *)
module sf_breakout #(parameter LENGTH_MM=500)(inout wire [7:0] a, b); endmodule

(* blackbox, rt_spec="parallac.cmod-a7-35t-clos-spine.v1" *)
module sf_switch(inout wire [7:0] down, up); endmodule

// One plane's switch in its own rack.
(* rt_spec="parallac.striped-plane-rack.v1" *)
module sf_plane_rack(inout wire [7:0] ports);
    wire [7:0] up;
    sf_switch switch(.down(ports), .up(up));
endmodule

// The switches of all planes in one enclosure.
(* rt_spec="parallac.striped-chassis.v1" *)
module sf_chassis #(parameter PLANES=8)(inout wire [8*PLANES-1:0] ports);
    genvar i;
    generate for (i = 0; i < PLANES; i = i + 1) begin : sw
        wire [7:0] up;
        sf_switch switch(.down(ports[8*i +: 8]), .up(up));
    end endgenerate
endmodule
