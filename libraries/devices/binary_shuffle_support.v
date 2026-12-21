// Configured endpoints; vendor identity and electrical pinouts remain unknown.
(* blackbox, rt_spec="configured.binary-shuffle-leaf.v1" *)
module binary_shuffle_leaf(inout wire [3:0] f0, f1, inout wire uplink); endmodule
// Black-box leaf cell bound to spec `configured.binary-shuffle-server.v1`. Ports:
// inout uplink.
(* blackbox, rt_spec="configured.binary-shuffle-server.v1" *)
module binary_shuffle_server(inout wire uplink); endmodule
// Black-box leaf cell bound to spec `configured.binary-shuffle-patch.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="configured.binary-shuffle-patch.v1" *)
module binary_shuffle_patch(inout wire a, b); endmodule
