// Source-configured showcase CLOS hardware. SYSTEM selects the original whose
// configured specification owns every fact (0 CM-5, 1 Summit, 2 Colossus). These are generic
// configured devices: no vendor product, chip inventory, electrical lane map
// or device geometry is asserted.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.computer.v1" : SYSTEM==1 ? "configured.showcase.summit.computer.v1" : "configured.showcase.colossus.computer.v1" *)
module rt_scl_computer #(parameter SYSTEM=0, NICS=1)(inout wire [NICS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [PORTS-1:0] p. Parameters: SYSTEM=0, PORTS=64.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.leaf.v1" : SYSTEM==1 ? "configured.showcase.summit.leaf.v1" : "configured.showcase.colossus.leaf.v1" *)
module rt_scl_leaf #(parameter SYSTEM=0, PORTS=64)(inout wire [PORTS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [PORTS-1:0] p. Parameters: SYSTEM=0, PORTS=64.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.spine.v1" : SYSTEM==1 ? "configured.showcase.summit.spine.v1" : "configured.showcase.colossus.spine.v1" *)
module rt_scl_spine #(parameter SYSTEM=0, PORTS=64)(inout wire [PORTS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [PORTS-1:0] p. Parameters: SYSTEM=0, PORTS=64.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.core.v1" : SYSTEM==1 ? "configured.showcase.summit.core.v1" : "configured.showcase.colossus.core.v1" *)
module rt_scl_core #(parameter SYSTEM=0, PORTS=64)(inout wire [PORTS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// SYSTEM=0, POSITIONS=8.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.compute_panel.v1" : SYSTEM==1 ? "configured.showcase.summit.compute_panel.v1" : "configured.showcase.colossus.compute_panel.v1" *)
module rt_scl_compute_panel #(parameter SYSTEM=0, POSITIONS=8)(inout wire [POSITIONS-1:0] front,back); endmodule

// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// SYSTEM=0, POSITIONS=32.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.leaf_panel.v1" : SYSTEM==1 ? "configured.showcase.summit.leaf_panel.v1" : "configured.showcase.colossus.leaf_panel.v1" *)
module rt_scl_leaf_panel #(parameter SYSTEM=0, POSITIONS=32)(inout wire [POSITIONS-1:0] front,back); endmodule

// Source-authored optical cable: medium, connector, strands and length only.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.fiber.v1" : SYSTEM==1 ? "configured.showcase.summit.fiber.v1" : "configured.showcase.colossus.fiber.v1" *)
module rt_scl_fiber #(parameter SYSTEM=0, LENGTH_MM=0)(inout wire a,b); endmodule

// Compute rack: NODES computers patched into the rack panel front. NIC k of
// every computer uses panel block k; within a block, positions follow the
// original decimal-text order of the row-wide computer ordinals
// FIRST..FIRST+NODES-1 (computer 10 sorts before computer 8). The panel back
// is the rack's trunk face, exported in physical position order.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.compute_rack.v1" : SYSTEM==1 ? "configured.showcase.summit.compute_rack.v1" : "configured.showcase.colossus.compute_rack.v1" *)
module rt_scl_compute_rack #(
    parameter SYSTEM=0, NODES=8, NICS=1, PANEL=8, FIRST=0, PATCH_MM=0
)(inout wire [PANEL-1:0] p);
    wire [PANEL-1:0] front;
    wire [NODES*NICS-1:0] nics, ordered;
    rt_scl_compute_panel #(.SYSTEM(SYSTEM),.POSITIONS(PANEL)) panel(.front(front),.back(p));
    genvar n,k;
    generate
        if(NODES<1 || NODES*NICS>PANEL) begin:invalid
            rt_error_showcase_clos_compute_rack_population fail();
        end
        for(n=0;n<NODES;n=n+1) begin:nodes
            rt_scl_computer #(.SYSTEM(SYSTEM),.NICS(NICS)) node(.p(nics[n*NICS+:NICS]));
        end
        for(k=0;k<NICS;k=k+1) begin:blocks
            rt_decimal_order_slots #(.FIRST(FIRST),.STEP(1),.COUNT(NODES)) order(
                .logical(ordered[k*NODES+:NODES]),.physical(front[k*NODES+:NODES]));
            for(n=0;n<NODES;n=n+1) begin:patches
                rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(PATCH_MM)) cable(
                    .a(nics[n*NICS+k]),.b(ordered[k*NODES+n]));
            end
        end
    endgenerate
endmodule

// Leaf rack: the leaf plus its endpoint patch panel. Attachment j is row
// entry LEAF+j*LEAVES and lands on leaf port j; panel positions follow the
// decimal-text order of those entry ordinals.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.leaf_rack.v1" : SYSTEM==1 ? "configured.showcase.summit.leaf_rack.v1" : "configured.showcase.colossus.leaf_rack.v1" *)
module rt_scl_leaf_rack #(
    parameter SYSTEM=0, PORTS=64, PANEL=32, LEAF=0, LEAVES=1, COUNT=1, DROP_MM=0
)(inout wire [PORTS-1:0] p, inout wire [PANEL-1:0] back);
    wire [PANEL-1:0] front;
    wire [COUNT-1:0] ordered;
    rt_scl_leaf #(.SYSTEM(SYSTEM),.PORTS(PORTS)) leaf(.p(p));
    rt_scl_leaf_panel #(.SYSTEM(SYSTEM),.POSITIONS(PANEL)) panel(.front(front),.back(back));
    genvar j;
    generate
        if(COUNT<1 || COUNT>PANEL || COUNT>PORTS) begin:invalid
            rt_error_showcase_clos_leaf_endpoint_capacity fail();
        end
        rt_decimal_order_slots #(.FIRST(LEAF),.STEP(LEAVES),.COUNT(COUNT)) order(
            .logical(ordered),.physical(front[COUNT-1:0]));
        for(j=0;j<COUNT;j=j+1) begin:drops
            rt_scl_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(DROP_MM)) cable(.a(ordered[j]),.b(p[j]));
        end
    endgenerate
endmodule

// Composition instantiating rt_scl_spine. Ports: inout [PORTS-1:0] p. Parameters:
// SYSTEM=0, PORTS=64.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.spine_rack.v1" : SYSTEM==1 ? "configured.showcase.summit.spine_rack.v1" : "configured.showcase.colossus.spine_rack.v1" *)
module rt_scl_spine_rack #(parameter SYSTEM=0, PORTS=64)(inout wire [PORTS-1:0] p);
    rt_scl_spine #(.SYSTEM(SYSTEM),.PORTS(PORTS)) spine(.p(p));
endmodule

// Composition instantiating rt_scl_core. Ports: inout [PORTS-1:0] p. Parameters:
// SYSTEM=0, PORTS=64.
(* rt_spec=SYSTEM==0 ? "configured.showcase.cm_5.core_rack.v1" : SYSTEM==1 ? "configured.showcase.summit.core_rack.v1" : "configured.showcase.colossus.core_rack.v1" *)
module rt_scl_core_rack #(parameter SYSTEM=0, PORTS=64)(inout wire [PORTS-1:0] p);
    rt_scl_core #(.SYSTEM(SYSTEM),.PORTS(PORTS)) core(.p(p));
endmodule
