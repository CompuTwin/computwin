// Configured OCP OPG256 dual-plane devices and racks. Optic catalog keys, face
// connectors and capacities follow the pinned source; no vendor part is implied.
(* blackbox, rt_spec="configured.opg256_full.computer.v1" *)
module rt_opg_full_computer(inout wire [17:0] p); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.leaf.v1`. Ports:
// inout [95:0] p.
(* blackbox, rt_spec="configured.opg256_full.leaf.v1" *)
module rt_opg_full_leaf(inout wire [95:0] p); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.fe_leaf.v1`. Ports:
// inout [159:0] p.
(* blackbox, rt_spec="configured.opg256_full.fe_leaf.v1" *)
module rt_opg_full_fe_leaf(inout wire [159:0] p); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.opg256_full.spine.v1" *)
module rt_opg_full_spine(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.fiber8.v1`. Ports: inout a;
// inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.opg256_full.fiber8.v1" *)
module rt_opg_full_fiber8 #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.fiber12.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.opg256_full.fiber12.v1" *)
module rt_opg_full_fiber12 #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.opg256_full.fiber16.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.opg256_full.fiber16.v1" *)
module rt_opg_full_fiber16 #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Four computers: sixteen backend CX8 faces and two frontend BF3 faces each.
(* rt_spec="configured.opg256_full.compute_rack.v1" *)
module rt_opg_full_compute_rack(inout wire [63:0] be, inout wire [7:0] fe);
    genvar c;
    generate for(c=0;c<4;c=c+1) begin:nodes
        rt_opg_full_computer node(.p({fe[c*2+:2],be[c*16+:16]}));
    end endgenerate
endmodule
// Backend leaf: ports 0..63 are two-face CX8 downlinks, 64..95 one-face 800G uplinks.
(* rt_spec="configured.opg256_full.leaf_rack.v1" *)
module rt_opg_full_leaf_rack(inout wire [63:0] down, inout wire [31:0] up);
    rt_opg_full_leaf leaf(.p({up,down}));
endmodule
// Frontend leaf: cages alternate four-face 4x200G and one-face 1x800G optics.
(* rt_spec="configured.opg256_full.fe_leaf_rack.v1" *)
module rt_opg_full_fe_leaf_rack(inout wire [159:0] p);
    rt_opg_full_fe_leaf leaf(.p(p));
endmodule
// Composition bound to spec `configured.opg256_full.spine_rack.v1` instantiating
// rt_opg_full_spine. Ports: inout [63:0] p.
(* rt_spec="configured.opg256_full.spine_rack.v1" *)
module rt_opg_full_spine_rack(inout wire [63:0] p);
    rt_opg_full_spine spine(.p(p));
endmodule
