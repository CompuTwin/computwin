// Exact configured DSF sketch inventory, not a vendor-qualified Meta deployment.
(* blackbox, rt_spec="configured.meta_dsf.computer.v1" *)
module rt_meta_dsf_computer(inout wire [7:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_dsf.leaf.v1`. Ports:
// inout [127:0] p.
(* blackbox, rt_spec="configured.meta_dsf.leaf.v1" *)
module rt_meta_dsf_leaf(inout wire [127:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_dsf.spine.v1`. Ports:
// inout [127:0] p.
(* blackbox, rt_spec="configured.meta_dsf.spine.v1" *)
module rt_meta_dsf_spine(inout wire [127:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_dsf.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=15000.
(* blackbox, rt_spec="configured.meta_dsf.fiber.v1" *)
module rt_meta_dsf_fiber #(parameter LENGTH_MM=15000)(inout wire a,b); endmodule

// Composition bound to spec `configured.meta_dsf.compute_rack.v1` instantiating
// rt_meta_dsf_computer, rt_meta_dsf_panel. Ports: inout [63:0] p. Parameters:
// PATCH_PANEL=0.
(* rt_spec="configured.meta_dsf.compute_rack.v1" *)
module rt_meta_dsf_compute_rack #(parameter PATCH_PANEL=0)(inout wire [63:0] p);
 genvar n;
 for(n=0;n<8;n=n+1) begin:nodes
  rt_meta_dsf_computer unit(.p(p[n*8+:8]));
 end
 if(PATCH_PANEL) begin:patch
  wire [63:0] front,back;
  rt_meta_dsf_panel pp1(.front(front),.back(back));
 end
endmodule
// Composition bound to spec `configured.meta_dsf.leaf_rack.v1` instantiating
// rt_meta_dsf_leaf. Ports: inout [1023:0] p.
(* rt_spec="configured.meta_dsf.leaf_rack.v1" *)
module rt_meta_dsf_leaf_rack(inout wire [1023:0] p);
 genvar n;
 for(n=0;n<8;n=n+1) begin:leaves
  rt_meta_dsf_leaf unit(.p(p[n*128+:128]));
 end
endmodule
// Composition bound to spec `configured.meta_dsf.spine_rack.v1` instantiating
// rt_meta_dsf_spine. Ports: inout [255:0] p.
(* rt_spec="configured.meta_dsf.spine_rack.v1" *)
module rt_meta_dsf_spine_rack(inout wire [255:0] p);
 genvar n;
 for(n=0;n<2;n=n+1) begin:spines
  rt_meta_dsf_spine unit(.p(p[n*128+:128]));
 end
endmodule

// Black-box leaf cell bound to spec `configured.meta_dsf.panel.v1`. Ports:
// inout [63:0] front; inout back.
(* blackbox, rt_spec="configured.meta_dsf.panel.v1" *)
module rt_meta_dsf_panel(inout wire [63:0] front,back); endmodule
