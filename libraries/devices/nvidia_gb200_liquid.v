// Configured ai_pod_960kw_16racks_liquid structure original: opaque part
// references only. The legacy expansion installs no optics and states no face rate.
(* blackbox, rt_spec="gb200.ai_pod_liquid.node.v1" *)
module rt_gb200l_node(inout wire [3:0] nic); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.leaf.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="gb200.ai_pod_liquid.leaf.v1" *)
module rt_gb200l_leaf(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="gb200.ai_pod_liquid.spine.v1" *)
module rt_gb200l_spine(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=1000.
(* blackbox, rt_spec="gb200.ai_pod_liquid.fiber.v1" *)
module rt_gb200l_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.panel_mpo8_8.v1`. Ports:
// inout [7:0] front; inout back.
(* blackbox, rt_spec="gb200.ai_pod_liquid.panel_mpo8_8.v1" *)
module rt_gb200l_panel_mpo8_8(inout wire [7:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.panel_mpo8_256.v1`. Ports:
// inout [255:0] front; inout back.
(* blackbox, rt_spec="gb200.ai_pod_liquid.panel_mpo8_256.v1" *)
module rt_gb200l_panel_mpo8_256(inout wire [255:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.panel_mpo24_36.v1`. Ports:
// inout [35:0] front; inout back.
(* blackbox, rt_spec="gb200.ai_pod_liquid.panel_mpo24_36.v1" *)
module rt_gb200l_panel_mpo24_36(inout wire [35:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.ai_pod_liquid.panel_mpo24_18.v1`. Ports:
// inout [17:0] front; inout back.
(* blackbox, rt_spec="gb200.ai_pod_liquid.panel_mpo24_18.v1" *)
module rt_gb200l_panel_mpo24_18(inout wire [17:0] front,back); endmodule
