// Configured one-face NIC optics: each NIC terminal is one physical cable end.
// PRODUCT selects the configured hardware: 0 = 100G SFP LC duplex, 1 = 200G QSFP-DD MPO8.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.computer.v1" : "lane.fanout.computer.v1" *)
module rt_fanout_computer #(parameter PRODUCT=0,NICS=16)(inout wire [NICS-1:0] p); endmodule
// Black-box leaf cell. Ports: inout [63:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.leaf.v1" : "lane.fanout.leaf.v1" *)
module rt_fanout_leaf #(parameter PRODUCT=0)(inout wire [63:0] p); endmodule
// Black-box leaf cell. Ports: inout [63:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.spine.v1" : "lane.fanout.spine.v1" *)
module rt_fanout_spine #(parameter PRODUCT=0)(inout wire [63:0] p); endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0, LENGTH_MM=1000.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.fiber.v1" : "lane.fanout.fiber.v1" *)
module rt_fanout_fiber #(parameter PRODUCT=0,LENGTH_MM=1000)(inout wire a,b); endmodule
// Black-box leaf cell. Ports: inout [NICS*16-1:0] front; inout back. Parameters:
// PRODUCT=0, NICS=16.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.compute_panel.v1" : "lane.fanout.compute_panel.v1" *)
module rt_fanout_compute_panel #(parameter PRODUCT=0,NICS=16)(inout wire [NICS*16-1:0] front,back); endmodule
// Black-box leaf cell. Ports: inout [31:0] front; inout back. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==1 ? "lane.cross_row.leaf_panel.v1" : "lane.fanout.leaf_panel.v1" *)
module rt_fanout_leaf_panel #(parameter PRODUCT=0)(inout wire [31:0] front,back); endmodule
// NIC-major panel order: position = decimal rank of NIC * 16 + decimal rank of
// the row-local computer ordinal. Logical index is nic*16 + computer.
module rt_fanout_nic_major_order #(parameter ORDINAL=0,NICS=16)(inout wire [NICS*16-1:0] logical_ports,physical_ports);
    wire [NICS*16-1:0] by_nic;
    genvar n,q;
    for(n=0;n<NICS;n=n+1) begin:computer_order
        rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(ORDINAL*16),.STEP(1)) order(
            .logical_ports(logical_ports[n*16+:16]),.physical_ports(by_nic[n*16+:16]));
    end
    for(q=0;q<16;q=q+1) begin:nic_order
        wire [NICS-1:0] logical,physical;
        rt_small_dc_decimal_permutation #(.COUNT(NICS),.FIRST(0),.STEP(1)) order(
            .logical_ports(logical),.physical_ports(physical));
        for(n=0;n<NICS;n=n+1) begin:bits
            assign logical[n]=by_nic[n*16+q];
            assign physical_ports[n*16+q]=physical[n];
        end
    end
endmodule
// Composition instantiating rt_fanout_compute_panel, rt_fanout_computer,
// rt_fanout_fiber, rt_fanout_nic_major_order. Ports: inout [NICS*16-1:0] p. Parameters:
// PRODUCT=0, NICS=16, ORDINAL=0.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.compute_rack.v1" : "lane.fanout.compute_rack.v1" *)
module rt_fanout_compute_rack #(parameter PRODUCT=0,NICS=16,ORDINAL=0)(inout wire [NICS*16-1:0] p);
    wire [NICS*16-1:0] front,ordered,nics;
    rt_fanout_compute_panel #(.PRODUCT(PRODUCT),.NICS(NICS)) panel(.front(front),.back(p));
    rt_fanout_nic_major_order #(.ORDINAL(ORDINAL),.NICS(NICS)) order(.logical_ports(ordered),.physical_ports(front));
    genvar c,n;
    for(c=0;c<16;c=c+1) begin:nodes
        rt_fanout_computer #(.PRODUCT(PRODUCT),.NICS(NICS)) unit(.p(nics[c*NICS+:NICS]));
        for(n=0;n<NICS;n=n+1) begin:patches
            rt_fanout_fiber #(.PRODUCT(PRODUCT)) cable(.a(nics[c*NICS+n]),.b(ordered[n*16+c]));
        end
    end
endmodule
// Composition instantiating rt_fanout_fiber, rt_fanout_leaf, rt_fanout_leaf_panel,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] down; inout up. Parameters:
// PRODUCT=0, ORDINAL=0, LEAVES=2.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.leaf_rack.v1" : "lane.fanout.leaf_rack.v1" *)
module rt_fanout_leaf_rack #(parameter PRODUCT=0,ORDINAL=0,LEAVES=2)(inout wire [31:0] down,up);
    wire [31:0] front,ordered;
    wire [63:0] ports;
    rt_fanout_leaf_panel #(.PRODUCT(PRODUCT)) panel(.front(front),.back(down));
    rt_small_dc_decimal_permutation #(.COUNT(32),.FIRST(ORDINAL),.STEP(LEAVES)) order(.logical_ports(ordered),.physical_ports(front));
    rt_fanout_leaf #(.PRODUCT(PRODUCT)) leaf(.p(ports));
    assign up=ports[63:32];
    genvar p;
    for(p=0;p<32;p=p+1) begin:patches
        rt_fanout_fiber #(.PRODUCT(PRODUCT)) cable(.a(ordered[p]),.b(ports[p]));
    end
endmodule
// Composition instantiating rt_fanout_spine. Ports: inout [63:0] p. Parameters:
// PRODUCT=0.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.spine_rack.v1" : "lane.fanout.spine_rack.v1" *)
module rt_fanout_spine_rack #(parameter PRODUCT=0)(inout wire [63:0] p);
    rt_fanout_spine #(.PRODUCT(PRODUCT)) spine(.p(p));
endmodule
