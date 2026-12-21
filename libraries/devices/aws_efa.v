// Configured inspired model, not an AWS hardware product definition.
(* blackbox, rt_spec="aws_efa.gpu.v1" *) module rt_efa_gpu(inout wire [7:0] nvlink); endmodule
(* blackbox, rt_spec="aws_efa.nvswitch.v1" *) module rt_efa_nvswitch(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="aws_efa.nvlink_incidence.v1" *) module rt_efa_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="aws_efa.fiber.v1" *) module rt_efa_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec="aws_efa.panel32.v1" *) module rt_efa_panel32(inout wire [31:0] front,back); endmodule
(* blackbox, rt_spec=POSITIONS==32 ? "aws_efa.panel32.v1" : POSITIONS==64 ? "aws_efa.panel64.v1" : POSITIONS==96 ? "aws_efa.panel96.v1" : POSITIONS==128 ? "aws_efa.panel128.v1" : POSITIONS==160 ? "aws_efa.panel160.v1" : POSITIONS==192 ? "aws_efa.panel192.v1" : POSITIONS==224 ? "aws_efa.panel224.v1" : "aws_efa.panel256.v1" *) module rt_efa_panel #(parameter POSITIONS=256)(inout wire [POSITIONS-1:0] front,back); endmodule
(* blackbox, rt_spec="aws_efa.leaf.v1" *) module rt_efa_leaf(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="aws_efa.spine.v1" *) module rt_efa_spine(inout wire [63:0] p); endmodule

// Composition bound to spec `aws_efa.computer.v1` instantiating rt_efa_gpu. Ports:
// inout [3:0] uplink; inout [63:0] nvlink.
(* rt_spec="aws_efa.computer.v1" *)
module rt_efa_computer(inout wire [3:0] uplink,inout wire [63:0] nvlink);
    genvar g;
    for(g=0;g<8;g=g+1) begin:gpus rt_efa_gpu chip(.nvlink(nvlink[g*8+:8])); end
endmodule

// Composition bound to spec `aws_efa.compute_rack.v1` instantiating rt_efa_computer,
// rt_efa_fiber, rt_efa_incidence, rt_efa_nvswitch, rt_efa_panel32,
// rt_full_bipartite_ports, rt_small_dc_decimal_permutation. Ports: inout [31:0] fabric.
// Parameters: ROW_ORDINAL=0.
(* rt_spec="aws_efa.compute_rack.v1" *)
module rt_efa_compute_rack #(parameter ROW_ORDINAL=0)(inout wire [31:0] fabric);
    wire [31:0] nics,front;
    wire [511:0] gpu_links,link_outputs,tray_ports;
    rt_efa_panel32 panel(.front(front),.back(fabric));
    rt_full_bipartite_ports #(.LEFT(64),.RIGHT(8)) pairing(.left(link_outputs),.right(tray_ports));
    genvar c,s,p;
    for(c=0;c<8;c=c+1) begin:computers
        rt_efa_computer unit(.uplink(nics[c*4+:4]),.nvlink(gpu_links[c*64+:64]));
    end
    for(s=0;s<8;s=s+1) begin:trays rt_efa_nvswitch unit(.p(tray_ports[s*64+:64])); end
    for(c=0;c<512;c=c+1) begin:incidences rt_efa_incidence link(.a(gpu_links[c]),.b(link_outputs[c])); end
    for(p=0;p<4;p=p+1) begin:planes
        wire [7:0] ordered;
        rt_small_dc_decimal_permutation #(.COUNT(8),.FIRST(ROW_ORDINAL*8),.STEP(1)) ordering(
            .logical_ports(ordered),.physical_ports(front[p*8+:8]));
        for(c=0;c<8;c=c+1) begin:patches
            rt_efa_fiber #(.LENGTH_MM(1000)) cable(.a(nics[c*4+p]),.b(ordered[c]));
        end
    end
endmodule

// Composition instantiating rt_efa_fiber, rt_efa_leaf, rt_efa_panel,
// rt_small_dc_decimal_permutation. Ports: inout [PANEL_COMPUTERS*4-1:0] down;
// inout [255:0] up. Parameters: COMPUTERS=64, PANEL_COMPUTERS=64.
(* rt_spec=PANEL_COMPUTERS*4==32 ? "aws_efa.leaf_rack32.v1" : PANEL_COMPUTERS*4==64 ? "aws_efa.leaf_rack64.v1" : PANEL_COMPUTERS*4==96 ? "aws_efa.leaf_rack96.v1" : PANEL_COMPUTERS*4==128 ? "aws_efa.leaf_rack128.v1" : PANEL_COMPUTERS*4==160 ? "aws_efa.leaf_rack160.v1" : PANEL_COMPUTERS*4==192 ? "aws_efa.leaf_rack192.v1" : PANEL_COMPUTERS*4==224 ? "aws_efa.leaf_rack224.v1" : "aws_efa.leaf_rack256.v1" *)
module rt_efa_leaf_rack #(parameter COMPUTERS=64, PANEL_COMPUTERS=64)(inout wire [PANEL_COMPUTERS*4-1:0] down,inout wire [255:0] up);
    wire [PANEL_COMPUTERS*4-1:0] front;
    wire [511:0] ports;
    rt_efa_panel #(.POSITIONS(PANEL_COMPUTERS*4)) panel(.front(front),.back(down));
    genvar l,p,c;
    for(l=0;l<8;l=l+1) begin:leaves
        rt_efa_leaf unit(.p(ports[l*64+:64]));
        assign up[l*32+:32]=ports[l*64+32+:32];
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [COMPUTERS-1:0] ordered;
        rt_small_dc_decimal_permutation #(.COUNT(COMPUTERS),.FIRST(0),.STEP(1)) ordering(
            .logical_ports(ordered),.physical_ports(front[p*COMPUTERS+:COMPUTERS]));
        for(c=0;c<COMPUTERS;c=c+1) begin:patches
            rt_efa_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[c]),.b(ports[(p+(c%2)*4)*64+c/2]));
        end
    end
endmodule

// Composition bound to spec `aws_efa.spine_rack.v1` instantiating rt_efa_spine. Ports:
// inout [127:0] p.
(* rt_spec="aws_efa.spine_rack.v1" *)
module rt_efa_spine_rack(inout wire [127:0] p);
    genvar s;
    for(s=0;s<2;s=s+1) begin:spines rt_efa_spine unit(.p(p[s*64+:64])); end
endmodule
