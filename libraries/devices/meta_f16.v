// Configured sketch devices, not vendor-qualified MiniPack hardware.
(* blackbox, rt_spec="configured.meta_f16.computer.v1" *)
module rt_meta_f16_computer(inout wire [15:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_f16.leaf.v1`. Ports:
// inout [127:0] p.
(* blackbox, rt_spec="configured.meta_f16.leaf.v1" *)
module rt_meta_f16_leaf(inout wire [127:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_f16.spine.v1`. Ports:
// inout [127:0] p.
(* blackbox, rt_spec="configured.meta_f16.spine.v1" *)
module rt_meta_f16_spine(inout wire [127:0] p); endmodule
// Black-box leaf cell bound to spec `configured.meta_f16.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=15000.
(* blackbox, rt_spec="configured.meta_f16.fiber.v1" *)
module rt_meta_f16_fiber #(parameter LENGTH_MM=15000)(inout wire a,b); endmodule

// Composition bound to spec `configured.meta_f16.compute_rack.v1` instantiating
// rt_meta_f16_computer. Ports: inout [31:0] p.
(* rt_spec="configured.meta_f16.compute_rack.v1" *)
module rt_meta_f16_compute_rack(inout wire [31:0] p);
 genvar n;
 for(n=0;n<2;n=n+1) begin:nodes
  rt_meta_f16_computer unit(.p(p[n*16+:16]));
 end
endmodule
// Composition bound to spec `configured.meta_f16.leaf_rack.v1` instantiating
// rt_meta_f16_leaf. Ports: inout [4095:0] p.
(* rt_spec="configured.meta_f16.leaf_rack.v1" *)
module rt_meta_f16_leaf_rack(inout wire [4095:0] p);
 genvar n;
 for(n=0;n<32;n=n+1) begin:leaves
  rt_meta_f16_leaf unit(.p(p[n*128+:128]));
 end
endmodule
// Composition bound to spec `configured.meta_f16.spine_rack.v1` instantiating
// rt_meta_f16_spine. Ports: inout [2047:0] p.
(* rt_spec="configured.meta_f16.spine_rack.v1" *)
module rt_meta_f16_spine_rack(inout wire [2047:0] p);
 genvar n;
 for(n=0;n<16;n=n+1) begin:spines
  rt_meta_f16_spine unit(.p(p[n*128+:128]));
 end
endmodule
