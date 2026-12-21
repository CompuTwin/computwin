// Configured parts of the oriented-frames design; no vendor identity claimed.
(* blackbox, rt_spec="oriented.computer.v1" *)
module od_computer(inout wire p); endmodule
(* blackbox, rt_spec="oriented.leaf.v1" *)
module od_leaf(inout wire down, up); endmodule
(* blackbox, rt_spec="oriented.hub.v1" *)
module od_hub(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="oriented.link.v1" *)
module od_link(inout wire a, b); endmodule
(* blackbox, rt_spec="oriented.trunk.v1" *)
module od_trunk(inout wire a, b); endmodule
