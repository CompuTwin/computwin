// Structured leaf-spine source family devices (RT-ARCH-381).
// Facts come only from the three legacy Starlark sources and their cited parts
// reference. No protocol or rate is stated there, so every terminal mode set is
// empty (unknown) and native physical admission rejects the cables explicitly.

// Edge computer; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.computer.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.computer.v1" *)
module rt_sls_edge_computer(inout wire b); endmodule
// Edge leaf; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.leaf.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.leaf.v1" *)
module rt_sls_edge_leaf(inout wire [51:0] p); endmodule
// Edge spine; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.spine.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.spine.v1" *)
module rt_sls_edge_spine(inout wire [31:0] p); endmodule
// Edge down cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.down_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.down_cable.v1" *)
module rt_sls_edge_down_cable(inout wire a,b); endmodule
// Edge up cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.up_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.up_cable.v1" *)
module rt_sls_edge_up_cable(inout wire a,b); endmodule
// Edge trunk mmr cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.trunk_mmr_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.trunk_mmr_cable.v1" *)
module rt_sls_edge_trunk_mmr_cable(inout wire a,b); endmodule
// Edge trunk row cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.trunk_row_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.trunk_row_cable.v1" *)
module rt_sls_edge_trunk_row_cable(inout wire a,b); endmodule
// Edge mmr panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.mmr_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.mmr_panel.v1" *)
module rt_sls_edge_mmr_panel(inout wire [5:0] front,back); endmodule
// Edge row panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.row_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.row_panel.v1" *)
module rt_sls_edge_row_panel(inout wire [5:0] front,back); endmodule
// Edge compute rack; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.compute_rack.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.edge.compute_rack.v1" *)
module rt_sls_edge_compute_rack(); endmodule
// Edge mmr frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.mmr_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.edge.mmr_frame.v1" *)
module rt_sls_edge_mmr_frame(inout wire [5:0] mmr_front,mmr_back);
    rt_sls_edge_mmr_panel p1(.front(mmr_front),.back(mmr_back));
endmodule
// Edge hda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.hda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.edge.hda_frame.v1" *)
module rt_sls_edge_hda_frame(inout wire [5:0] mmr_front,mmr_back, inout wire [5:0] row0_front,row0_back, inout wire [5:0] row1_front,row1_back);
    rt_sls_edge_mmr_panel p1_mmr(.front(mmr_front),.back(mmr_back));
    rt_sls_edge_row_panel p1_row0(.front(row0_front),.back(row0_back));
    rt_sls_edge_row_panel p1_row1(.front(row1_front),.back(row1_back));
endmodule
// Edge eda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.edge.eda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.edge.eda_frame.v1" *)
module rt_sls_edge_eda_frame(inout wire [5:0] row_front,row_back);
    rt_sls_edge_row_panel p1(.front(row_front),.back(row_back));
endmodule

// Pod computer; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.computer.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.computer.v1" *)
module rt_sls_pod_computer(inout wire [3:0] p, inout wire [7:0] b); endmodule
// Pod leaf; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.leaf.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.leaf.v1" *)
module rt_sls_pod_leaf(inout wire [63:0] p); endmodule
// Pod spine; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.spine.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.spine.v1" *)
module rt_sls_pod_spine(inout wire [63:0] p); endmodule
// Pod down cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.down_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.down_cable.v1" *)
module rt_sls_pod_down_cable(inout wire a,b); endmodule
// Pod up cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.up_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.up_cable.v1" *)
module rt_sls_pod_up_cable(inout wire a,b); endmodule
// Pod trunk mmr cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.trunk_mmr_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.trunk_mmr_cable.v1" *)
module rt_sls_pod_trunk_mmr_cable(inout wire a,b); endmodule
// Pod trunk row cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.trunk_row_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.trunk_row_cable.v1" *)
module rt_sls_pod_trunk_row_cable(inout wire a,b); endmodule
// Pod mmr panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.mmr_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.mmr_panel.v1" *)
module rt_sls_pod_mmr_panel(inout wire [35:0] front,back); endmodule
// Pod row panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.row_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.row_panel.v1" *)
module rt_sls_pod_row_panel(inout wire [17:0] front,back); endmodule
// Pod compute rack; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.compute_rack.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.pod.compute_rack.v1" *)
module rt_sls_pod_compute_rack(); endmodule
// Pod mmr frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.mmr_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.pod.mmr_frame.v1" *)
module rt_sls_pod_mmr_frame(inout wire [35:0] mmr_front,mmr_back);
    rt_sls_pod_mmr_panel p1(.front(mmr_front),.back(mmr_back));
endmodule
// Pod hda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.hda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.pod.hda_frame.v1" *)
module rt_sls_pod_hda_frame(inout wire [35:0] mmr_front,mmr_back, inout wire [17:0] row0_front,row0_back, inout wire [17:0] row1_front,row1_back);
    rt_sls_pod_mmr_panel p1_mmr(.front(mmr_front),.back(mmr_back));
    rt_sls_pod_row_panel p1_row0(.front(row0_front),.back(row0_back));
    rt_sls_pod_row_panel p1_row1(.front(row1_front),.back(row1_back));
endmodule
// Pod eda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.pod.eda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.pod.eda_frame.v1" *)
module rt_sls_pod_eda_frame(inout wire [17:0] row_front,row_back);
    rt_sls_pod_row_panel p1(.front(row_front),.back(row_back));
endmodule

// Ent computer; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.computer.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.computer.v1" *)
module rt_sls_ent_computer(inout wire b); endmodule
// Ent leaf; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.leaf.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.leaf.v1" *)
module rt_sls_ent_leaf(inout wire [55:0] p); endmodule
// Ent spine; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.spine.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.spine.v1" *)
module rt_sls_ent_spine(inout wire [63:0] p); endmodule
// Ent down cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.down_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.down_cable.v1" *)
module rt_sls_ent_down_cable(inout wire a,b); endmodule
// Ent up cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.up_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.up_cable.v1" *)
module rt_sls_ent_up_cable(inout wire a,b); endmodule
// Ent trunk mmr cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.trunk_mmr_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.trunk_mmr_cable.v1" *)
module rt_sls_ent_trunk_mmr_cable(inout wire a,b); endmodule
// Ent trunk row cable; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.trunk_row_cable.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.trunk_row_cable.v1" *)
module rt_sls_ent_trunk_row_cable(inout wire a,b); endmodule
// Ent mmr panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.mmr_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.mmr_panel.v1" *)
module rt_sls_ent_mmr_panel(inout wire [11:0] front,back); endmodule
// Ent row panel; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.row_panel.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.row_panel.v1" *)
module rt_sls_ent_row_panel(inout wire [5:0] front,back); endmodule
// Ent compute rack; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.compute_rack.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* blackbox, rt_spec="structured_leaf_spine.ent.compute_rack.v1" *)
module rt_sls_ent_compute_rack(); endmodule
// Ent mmr frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.mmr_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.ent.mmr_frame.v1" *)
module rt_sls_ent_mmr_frame(inout wire [11:0] mmr_front,mmr_back);
    rt_sls_ent_mmr_panel p1(.front(mmr_front),.back(mmr_back));
endmodule
// Ent hda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.hda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.ent.hda_frame.v1" *)
module rt_sls_ent_hda_frame(inout wire [11:0] mmr_front,mmr_back, inout wire [5:0] row0_front,row0_back, inout wire [5:0] row1_front,row1_back);
    rt_sls_ent_mmr_panel p1_mmr(.front(mmr_front),.back(mmr_back));
    rt_sls_ent_row_panel p1_row0(.front(row0_front),.back(row0_back));
    rt_sls_ent_row_panel p1_row1(.front(row1_front),.back(row1_back));
endmodule
// Ent eda frame; authored interface from
// specifications/configured/structured-leaf-spine.json, component `structured_leaf_spine.ent.eda_frame.v1`.
// This configured source is not a vendor specification; protocol and rates remain unknown.
(* rt_spec="structured_leaf_spine.ent.eda_frame.v1" *)
module rt_sls_ent_eda_frame(inout wire [5:0] row_front,row_back);
    rt_sls_ent_row_panel p1(.front(row_front),.back(row_back));
endmodule

