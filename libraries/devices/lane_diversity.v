// Whole-face configured lane-diversity devices; electrical lane maps stay unknown.
(* blackbox, rt_spec="lane.single.computer.v1" *) module rt_single_trunk_computer(inout wire p); endmodule
(* blackbox, rt_spec="lane.single.leaf.v1" *) module rt_single_trunk_leaf(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="lane.single.spine.v1" *) module rt_single_trunk_spine(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="lane.single.panel16.v1" *) module rt_single_trunk_panel(inout wire [15:0] front,back); endmodule
(* blackbox, rt_spec="lane.single.fiber.v1" *) module rt_single_trunk_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule

// Composition bound to spec `lane.single.compute_rack.v1` instantiating
// rt_single_trunk_computer, rt_single_trunk_fiber, rt_single_trunk_panel,
// rt_small_dc_decimal_permutation. Ports: inout [15:0] p. Parameters: ORDINAL=0.
(* rt_spec="lane.single.compute_rack.v1" *)
module rt_single_trunk_compute_rack #(parameter ORDINAL=0)(inout wire [15:0] p);
    wire [15:0] front,ordered,nics;
    rt_single_trunk_panel panel(.front(front),.back(p));
    rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(ORDINAL*16),.STEP(1)) order(
        .logical_ports(ordered),.physical_ports(front));
    genvar c;
    for(c=0;c<16;c=c+1) begin:nodes
        rt_single_trunk_computer unit(.p(nics[c]));
        rt_single_trunk_fiber patch(.a(nics[c]),.b(ordered[c]));
    end
endmodule
// Composition bound to spec `lane.single.leaf_rack.v1` instantiating
// rt_single_trunk_fiber, rt_single_trunk_leaf, rt_single_trunk_panel,
// rt_small_dc_decimal_permutation. Ports: inout [15:0] down; inout up. Parameters:
// ORDINAL=0, LEAVES=4.
(* rt_spec="lane.single.leaf_rack.v1" *)
module rt_single_trunk_leaf_rack #(parameter ORDINAL=0,LEAVES=4)(inout wire [15:0] down,up);
    wire [15:0] front,ordered;
    wire [31:0] ports;
    rt_single_trunk_panel panel(.front(front),.back(down));
    rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(ORDINAL),.STEP(LEAVES)) order(
        .logical_ports(ordered),.physical_ports(front));
    rt_single_trunk_leaf leaf(.p(ports));
    assign up=ports[31:16];
    genvar p;
    for(p=0;p<16;p=p+1) begin:patches
        rt_single_trunk_fiber cable(.a(ordered[p]),.b(ports[p]));
    end
endmodule
// Composition bound to spec `lane.single.spine_rack.v1` instantiating
// rt_single_trunk_spine. Ports: inout [31:0] p.
(* rt_spec="lane.single.spine_rack.v1" *)
module rt_single_trunk_spine_rack(inout wire [31:0] p);
    rt_single_trunk_spine spine(.p(p));
endmodule
