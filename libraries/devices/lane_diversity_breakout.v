// Configured two-face switch optics; each face is one physical MPO8 cable end.
(* blackbox, rt_spec="lane.breakout.computer.v1" *) module rt_breakout_computer(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="lane.breakout.leaf.v1" *) module rt_breakout_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="lane.breakout.spine.v1" *) module rt_breakout_spine(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="lane.breakout.fiber.v1" *) module rt_breakout_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec=POSITIONS==16 ? "lane.breakout.panel16.v1" : POSITIONS==32 ? "lane.breakout.panel32.v1" : POSITIONS==48 ? "lane.breakout.panel48.v1" : "lane.breakout.panel64.v1" *)
module rt_breakout_panel #(parameter POSITIONS=32)(inout wire [POSITIONS-1:0] front,back); endmodule
// Composition bound to spec `lane.breakout.compute_rack.v1` instantiating
// rt_breakout_computer, rt_breakout_fiber, rt_breakout_panel,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] p. Parameters: ORDINAL=0.
(* rt_spec="lane.breakout.compute_rack.v1" *)
module rt_breakout_compute_rack #(parameter ORDINAL=0)(inout wire [31:0] p);
    wire [31:0] front,ordered,nics;
    rt_breakout_panel #(.POSITIONS(32)) panel(.front(front),.back(p));
    genvar plane,c;
    for(plane=0;plane<2;plane=plane+1) begin:orders
        rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(ORDINAL*16),.STEP(1)) order(
            .logical_ports(ordered[plane*16+:16]),.physical_ports(front[plane*16+:16]));
    end
    for(c=0;c<16;c=c+1) begin:nodes
        rt_breakout_computer unit(.p({nics[16+c],nics[c]}));
        for(plane=0;plane<2;plane=plane+1) begin:patches
            rt_breakout_fiber cable(.a(nics[plane*16+c]),.b(ordered[plane*16+c]));
        end
    end
endmodule
// Composition instantiating rt_breakout_fiber, rt_breakout_leaf, rt_breakout_panel,
// rt_small_dc_decimal_permutation. Ports: inout [RACKS*16-1:0] down; inout up.
// Parameters: RACKS=4.
(* rt_spec=RACKS==1 ? "lane.breakout.leaf_rack1.v1" : RACKS==2 ? "lane.breakout.leaf_rack2.v1" : RACKS==3 ? "lane.breakout.leaf_rack3.v1" : "lane.breakout.leaf_rack4.v1" *)
module rt_breakout_leaf_rack #(parameter RACKS=4)(inout wire [RACKS*16-1:0] down,up);
    wire [RACKS*16-1:0] front,ordered;
    wire [127:0] ports;
    rt_breakout_panel #(.POSITIONS(RACKS*16)) panel(.front(front),.back(down));
    rt_small_dc_decimal_permutation #(.COUNT(RACKS*16),.FIRST(0),.STEP(1)) order(.logical_ports(ordered),.physical_ports(front));
    rt_breakout_leaf leaf(.p(ports));
    // Uplinks occupy the first RACKS*16 upper-half ports; unused cages stay installed.
    assign up=ports[64+:RACKS*16];
    genvar p;
    for(p=0;p<RACKS*16;p=p+1) begin:patches
        rt_breakout_fiber cable(.a(ordered[p]),.b(ports[p]));
    end
endmodule
// Composition bound to spec `lane.breakout.spine_rack.v1` instantiating
// rt_breakout_spine. Ports: inout [127:0] p.
(* rt_spec="lane.breakout.spine_rack.v1" *)
module rt_breakout_spine_rack(inout wire [127:0] p);
    rt_breakout_spine spine(.p(p));
endmodule
