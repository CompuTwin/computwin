// Reusable source-configured 100G LC devices and rack composition.

// Black-box leaf cell bound to spec `configured.fat_tree.computer.v1`. Ports:
// inout [0:0] p.
(* blackbox, rt_spec="configured.fat_tree.computer.v1" *)
module rt_ft_computer(inout wire [0:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree.leaf.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree.leaf.v1" *)
module rt_ft_leaf(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree.spine.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree.spine.v1" *)
module rt_ft_spine(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree.core.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.fat_tree.core.v1" *)
module rt_ft_core(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.fat_tree.fiber.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=2000.
(* blackbox, rt_spec="configured.fat_tree.fiber.v1" *)
module rt_ft_fiber #(parameter LENGTH_MM=2000)(inout wire a,b); endmodule

// Composition bound to spec `configured.fat_tree.computer_rack.v1` instantiating
// rt_ft_computer. Ports: inout [1:0] p.
(* rt_spec="configured.fat_tree.computer_rack.v1" *)
module rt_ft_computer_rack(inout wire [1:0] p);
 genvar n; generate for(n=0;n<2;n=n+1) begin:nodes rt_ft_computer node(.p(p[n])); end endgenerate
endmodule

// Composition bound to spec `configured.fat_tree.leaf_rack.v1` instantiating
// rt_ft_leaf. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree.leaf_rack.v1" *)
module rt_ft_leaf_rack(inout wire [3:0] p); rt_ft_leaf leaf(.p(p)); endmodule

// Composition bound to spec `configured.fat_tree.spine_rack.v1` instantiating
// rt_ft_spine. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree.spine_rack.v1" *)
module rt_ft_spine_rack(inout wire [3:0] p); rt_ft_spine spine(.p(p)); endmodule

// Composition bound to spec `configured.fat_tree.core_rack.v1` instantiating
// rt_ft_core. Ports: inout [3:0] p.
(* rt_spec="configured.fat_tree.core_rack.v1" *)
module rt_ft_core_rack(inout wire [3:0] p); rt_ft_core core(.p(p)); endmodule
