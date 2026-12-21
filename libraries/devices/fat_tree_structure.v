// Separate structural source: no installed optics, unknown switch/cable rate.
// Unused passive panel inventory remains explicit.

// Black-box leaf cell bound to spec `configured.fat_tree_structure.computer.v1`. Ports:
// inout [0:0] p.
(* blackbox, rt_spec="configured.fat_tree_structure.computer.v1" *)
module rt_fts_computer(inout wire [0:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.leaf.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree_structure.leaf.v1" *)
module rt_fts_leaf(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.spine.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree_structure.spine.v1" *)
module rt_fts_spine(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.core.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree_structure.core.v1" *)
module rt_fts_core(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=2000.
(* blackbox, rt_spec="configured.fat_tree_structure.fiber.v1" *)
module rt_fts_fiber #(parameter LENGTH_MM=2000)(inout wire a,b); endmodule

// Composition bound to spec `configured.fat_tree_structure.computer_rack.v1`
// instantiating rt_fts_compute_panel, rt_fts_computer. Ports: inout [1:0] p.
(* rt_spec="configured.fat_tree_structure.computer_rack.v1" *)
module rt_fts_computer_rack(inout wire [1:0] p);
 genvar n; generate for(n=0;n<2;n=n+1) begin:nodes rt_fts_computer node(.p(p[n])); end endgenerate
 wire [1:0] front, back;
 rt_fts_compute_panel pp1(.front(front),.back(back));
endmodule

// Composition bound to spec `configured.fat_tree_structure.leaf_rack.v1` instantiating
// rt_fts_leaf, rt_fts_leaf_panel. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree_structure.leaf_rack.v1" *)
module rt_fts_leaf_rack(inout wire [3:0] p);
 rt_fts_leaf leaf(.p(p));
 wire [3:0] front, back;
 rt_fts_leaf_panel pp1(.front(front),.back(back));
endmodule

// Composition bound to spec `configured.fat_tree_structure.spine_rack.v1` instantiating
// rt_fts_spine. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree_structure.spine_rack.v1" *)
module rt_fts_spine_rack(inout wire [3:0] p); rt_fts_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.fat_tree_structure.core_rack.v1` instantiating
// rt_fts_core. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree_structure.core_rack.v1" *)
module rt_fts_core_rack(inout wire [3:0] p); rt_fts_core core(.p(p)); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.compute_panel.v1`.
// Ports: inout [1:0] front; inout back.
(* blackbox, rt_spec="configured.fat_tree_structure.compute_panel.v1" *)
module rt_fts_compute_panel(inout wire [1:0] front, back); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree_structure.leaf_panel.v1`.
// Ports: inout [3:0] front; inout back.
(* blackbox, rt_spec="configured.fat_tree_structure.leaf_panel.v1" *)
module rt_fts_leaf_panel(inout wire [3:0] front, back); endmodule
