// Configured inspired model, not an Azure hardware product definition.
(* blackbox, rt_spec="azure_ai.gpu.v1" *) module rt_azure_gpu(inout wire [7:0] nvlink); endmodule
(* blackbox, rt_spec="azure_ai.nvswitch.v1" *) module rt_azure_nvswitch(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="azure_ai.nvlink_incidence.v1" *) module rt_azure_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="azure_ai.fiber.v1" *) module rt_azure_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec="azure_ai.panel32.v1" *) module rt_azure_panel32(inout wire [31:0] front,back); endmodule
(* blackbox, rt_spec=POSITIONS==32 ? "azure_ai.panel32.v1" : POSITIONS==64 ? "azure_ai.panel64.v1" : POSITIONS==96 ? "azure_ai.panel96.v1" : POSITIONS==128 ? "azure_ai.panel128.v1" : POSITIONS==160 ? "azure_ai.panel160.v1" : POSITIONS==192 ? "azure_ai.panel192.v1" : POSITIONS==224 ? "azure_ai.panel224.v1" : "azure_ai.panel256.v1" *) module rt_azure_panel #(parameter POSITIONS=256)(inout wire [POSITIONS-1:0] front,back); endmodule
(* blackbox, rt_spec="azure_ai.leaf.v1" *) module rt_azure_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="azure_ai.spine.v1" *) module rt_azure_spine(inout wire [127:0] p); endmodule

// Composition bound to spec `azure_ai.computer.v1` instantiating rt_azure_gpu. Ports:
// inout [3:0] uplink; inout [63:0] nvlink.
(* rt_spec="azure_ai.computer.v1" *)
module rt_azure_computer(inout wire [3:0] uplink,inout wire [63:0] nvlink);
    genvar g;
    for(g=0;g<8;g=g+1) begin:gpus rt_azure_gpu chip(.nvlink(nvlink[g*8+:8])); end
endmodule

// Composition bound to spec `azure_ai.compute_rack.v1` instantiating rt_azure_computer,
// rt_azure_fiber, rt_azure_incidence, rt_azure_nvswitch, rt_azure_panel32,
// rt_full_bipartite_ports, rt_small_dc_decimal_permutation. Ports: inout [31:0] fabric.
// Parameters: ROW_ORDINAL=0.
(* rt_spec="azure_ai.compute_rack.v1" *)
module rt_azure_compute_rack #(parameter ROW_ORDINAL=0)(inout wire [31:0] fabric);
    wire [31:0] nics,front;
    wire [511:0] gpu_links,link_outputs,tray_ports;
    rt_azure_panel32 panel(.front(front),.back(fabric));
    rt_full_bipartite_ports #(.LEFT(64),.RIGHT(8)) pairing(.left(link_outputs),.right(tray_ports));
    genvar c,s,p;
    for(c=0;c<8;c=c+1) begin:computers
        rt_azure_computer unit(.uplink(nics[c*4+:4]),.nvlink(gpu_links[c*64+:64]));
    end
    for(s=0;s<8;s=s+1) begin:trays rt_azure_nvswitch unit(.p(tray_ports[s*64+:64])); end
    for(c=0;c<512;c=c+1) begin:incidences rt_azure_incidence link(.a(gpu_links[c]),.b(link_outputs[c])); end
    for(p=0;p<4;p=p+1) begin:planes
        wire [7:0] ordered;
        rt_small_dc_decimal_permutation #(.COUNT(8),.FIRST(ROW_ORDINAL*8),.STEP(1)) ordering(
            .logical_ports(ordered),.physical_ports(front[p*8+:8]));
        for(c=0;c<8;c=c+1) begin:patches
            rt_azure_fiber #(.LENGTH_MM(1000)) cable(.a(nics[c*4+p]),.b(ordered[c]));
        end
    end
endmodule

// Composition instantiating rt_azure_fiber, rt_azure_leaf, rt_azure_panel,
// rt_small_dc_decimal_permutation. Ports: inout [PANEL_COMPUTERS*4-1:0] down;
// inout [255:0] up. Parameters: COMPUTERS=64, PANEL_COMPUTERS=64.
(* rt_spec=PANEL_COMPUTERS*4==32 ? "azure_ai.leaf_rack32.v1" : PANEL_COMPUTERS*4==64 ? "azure_ai.leaf_rack64.v1" : PANEL_COMPUTERS*4==96 ? "azure_ai.leaf_rack96.v1" : PANEL_COMPUTERS*4==128 ? "azure_ai.leaf_rack128.v1" : PANEL_COMPUTERS*4==160 ? "azure_ai.leaf_rack160.v1" : PANEL_COMPUTERS*4==192 ? "azure_ai.leaf_rack192.v1" : PANEL_COMPUTERS*4==224 ? "azure_ai.leaf_rack224.v1" : "azure_ai.leaf_rack256.v1" *)
module rt_azure_leaf_rack #(parameter COMPUTERS=64, PANEL_COMPUTERS=64)(inout wire [PANEL_COMPUTERS*4-1:0] down,inout wire [255:0] up);
    wire [PANEL_COMPUTERS*4-1:0] front;
    wire [511:0] ports;
    rt_azure_panel #(.POSITIONS(PANEL_COMPUTERS*4)) panel(.front(front),.back(down));
    genvar l,p,c;
    for(l=0;l<4;l=l+1) begin:leaves
        rt_azure_leaf unit(.p(ports[l*128+:128]));
        assign up[l*64+:64]=ports[l*128+64+:64];
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [COMPUTERS-1:0] ordered;
        rt_small_dc_decimal_permutation #(.COUNT(COMPUTERS),.FIRST(0),.STEP(1)) ordering(
            .logical_ports(ordered),.physical_ports(front[p*COMPUTERS+:COMPUTERS]));
        for(c=0;c<COMPUTERS;c=c+1) begin:patches
            rt_azure_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[c]),.b(ports[p*128+c]));
        end
    end
endmodule

// Composition bound to spec `azure_ai.spine_rack.v1` instantiating rt_azure_spine.
// Ports: inout [639:0] p.
(* rt_spec="azure_ai.spine_rack.v1" *)
module rt_azure_spine_rack(inout wire [639:0] p);
    genvar s;
    for(s=0;s<5;s=s+1) begin:spines rt_azure_spine unit(.p(p[s*128+:128])); end
endmodule
