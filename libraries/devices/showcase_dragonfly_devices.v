// Source-configured showcase Dragonfly hardware. SYSTEM selects the original whose
// configured specification owns every fact (0 Alps, 1 Aurora, 2 El Capitan,
// 3 Frontier, 4 LUMI). These are generic configured devices: no vendor product,
// chip inventory, electrical lane map or device geometry is asserted.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.alps.computer.v1" : SYSTEM==1 ? "configured.showcase.aurora.computer.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.computer.v1" : SYSTEM==3 ? "configured.showcase.frontier.computer.v1" : "configured.showcase.lumi.computer.v1" *)
module rt_sdf_computer #(parameter SYSTEM=4, NICS=4)(inout wire [NICS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [PORTS-1:0] p. Parameters: SYSTEM=4, PORTS=64.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.alps.switch.v1" : SYSTEM==1 ? "configured.showcase.aurora.switch.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.switch.v1" : SYSTEM==3 ? "configured.showcase.frontier.switch.v1" : "configured.showcase.lumi.switch.v1" *)
module rt_sdf_switch #(parameter SYSTEM=4, PORTS=64)(inout wire [PORTS-1:0] p); endmodule

// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// SYSTEM=4, POSITIONS=32.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.alps.compute_panel.v1" : SYSTEM==1 ? "configured.showcase.aurora.compute_panel.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.compute_panel.v1" : SYSTEM==3 ? "configured.showcase.frontier.compute_panel.v1" : "configured.showcase.lumi.compute_panel.v1" *)
module rt_sdf_compute_panel #(parameter SYSTEM=4, POSITIONS=32)(inout wire [POSITIONS-1:0] front,back); endmodule

// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// SYSTEM=4, POSITIONS=64.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.alps.switch_panel.v1" : SYSTEM==1 ? "configured.showcase.aurora.switch_panel.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.switch_panel.v1" : SYSTEM==3 ? "configured.showcase.frontier.switch_panel.v1" : "configured.showcase.lumi.switch_panel.v1" *)
module rt_sdf_switch_panel #(parameter SYSTEM=4, POSITIONS=64)(inout wire [POSITIONS-1:0] front,back); endmodule

// Source-authored optical cable: medium, connector, strands and length only.
(* blackbox, rt_spec=SYSTEM==0 ? "configured.showcase.alps.fiber.v1" : SYSTEM==1 ? "configured.showcase.aurora.fiber.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.fiber.v1" : SYSTEM==3 ? "configured.showcase.frontier.fiber.v1" : "configured.showcase.lumi.fiber.v1" *)
module rt_sdf_fiber #(parameter SYSTEM=4, LENGTH_MM=0)(inout wire a,b); endmodule

// Compute rack: NODES computers patched straight into the rack panel front;
// the panel back is the rack's trunk face. Partial racks keep the full panel.
(* rt_spec=SYSTEM==0 ? "configured.showcase.alps.compute_rack.v1" : SYSTEM==1 ? "configured.showcase.aurora.compute_rack.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.compute_rack.v1" : SYSTEM==3 ? "configured.showcase.frontier.compute_rack.v1" : "configured.showcase.lumi.compute_rack.v1" *)
module rt_sdf_compute_rack #(parameter SYSTEM=4, NODES=8, NICS=4, PANEL=32, PATCH_MM=0)(inout wire [PANEL-1:0] p);
    wire [PANEL-1:0] front;
    wire [NODES*NICS-1:0] nics;
    rt_sdf_compute_panel #(.SYSTEM(SYSTEM),.POSITIONS(PANEL)) panel(.front(front),.back(p));
    genvar n,i;
    generate
        if(NODES<1 || NODES*NICS>PANEL) begin:invalid
            rt_error_showcase_dragonfly_compute_rack_population fail();
        end
        for(n=0;n<NODES;n=n+1) begin:nodes
            rt_sdf_computer #(.SYSTEM(SYSTEM),.NICS(NICS)) node(.p(nics[n*NICS+:NICS]));
        end
        for(i=0;i<NODES*NICS;i=i+1) begin:patches
            rt_sdf_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(PATCH_MM)) cable(.a(nics[i]),.b(front[i]));
        end
    endgenerate
endmodule

// Group switch rack: the router plus its endpoint patch panel. Panel slots
// hold this router's endpoint attachments in rt_dragonfly_panel_slots order;
// the j-th attachment lands on router port ENDPOINT_PORT+j.
(* rt_spec=SYSTEM==0 ? "configured.showcase.alps.switch_rack.v1" : SYSTEM==1 ? "configured.showcase.aurora.switch_rack.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.switch_rack.v1" : SYSTEM==3 ? "configured.showcase.frontier.switch_rack.v1" : "configured.showcase.lumi.switch_rack.v1" *)
module rt_sdf_switch_rack #(
    parameter SYSTEM=4, PORTS=64, PANEL=64, ENTRIES=0, SWITCHES=1, SWITCH=0,
    ENTRIES_PER_RACK=1, ENDPOINT_PORT=0, DROP_MM=0
)(inout wire [PORTS-1:0] p, inout wire [PANEL-1:0] back);
    localparam COUNT=SWITCH<ENTRIES ? (ENTRIES-SWITCH+SWITCHES-1)/SWITCHES : 0;
    wire [PANEL-1:0] front;
    rt_sdf_switch #(.SYSTEM(SYSTEM),.PORTS(PORTS)) group(.p(p));
    rt_sdf_switch_panel #(.SYSTEM(SYSTEM),.POSITIONS(PANEL)) panel(.front(front),.back(back));
    genvar j;
    generate
        if(COUNT<1 || COUNT>PANEL || ENDPOINT_PORT+COUNT>PORTS) begin:invalid
            rt_error_showcase_dragonfly_switch_endpoint_capacity fail();
        end else begin:attached
            wire [COUNT-1:0] ordered;
            rt_dragonfly_panel_slots #(.ENTRIES(ENTRIES),.SWITCHES(SWITCHES),.SWITCH(SWITCH),
                .ENTRIES_PER_RACK(ENTRIES_PER_RACK)) order(.logical(ordered),.physical(front[COUNT-1:0]));
            for(j=0;j<COUNT;j=j+1) begin:drops
                rt_sdf_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(DROP_MM)) cable(.a(ordered[j]),.b(p[ENDPOINT_PORT+j]));
            end
        end
    endgenerate
endmodule
