// Configured demonstrator endpoints and patch leads; no vendor identity claimed.
(* blackbox, rt_spec="configured.designer-shuffle-server.v1" *)
module designer_shuffle_server(inout wire uplink); endmodule
// Black-box leaf cell bound to spec `configured.designer-shuffle-patch.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.designer-shuffle-patch.v1" *)
module designer_shuffle_patch(inout wire a, b); endmodule
// Black-box leaf cell bound to spec `configured.designer-shuffle-edge.v1`. Ports:
// inout panel; inout backbone.
(* blackbox, rt_spec="configured.designer-shuffle-edge.v1" *)
module designer_shuffle_edge(inout wire panel, backbone); endmodule
// Black-box leaf cell bound to spec `configured.designer-shuffle-backbone.v1`. Ports:
// inout [3:0] ports.
(* blackbox, rt_spec="configured.designer-shuffle-backbone.v1" *)
module designer_shuffle_backbone(inout wire [3:0] ports); endmodule
// Black-box leaf cell bound to spec `configured.designer-shuffle-leaf.v1`. Ports:
// inout [3:0] f0; inout uplink.
(* blackbox, rt_spec="configured.designer-shuffle-leaf.v1" *)
module designer_shuffle_leaf(inout wire [3:0] f0, inout wire uplink); endmodule
