// Generic source identities, not product models. Unknown chip/connector facts stay unknown.
(* blackbox, rt_spec="datacenter.gpu.v1" *) module dc_gpu(inout wire nvlink); endmodule
(* blackbox, rt_spec="datacenter.nvswitch_tray.v1" *) module dc_nvswitch(inout wire [63:0] nvlink); endmodule
(* blackbox, rt_spec="datacenter.nvlink_incidence.v1" *) module dc_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="datacenter.fiber.v1" *) module rt_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* blackbox, rt_spec="datacenter.panel16.v1" *) module dc_panel16(inout wire [15:0] front,back); endmodule
(* blackbox, rt_spec="datacenter.panel64.v1" *) module dc_panel64(inout wire [63:0] front,back); endmodule
(* blackbox, rt_spec="datacenter.leaf.v1" *) module dc_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="datacenter.spine.v1" *) module dc_spine(inout wire [63:0] p); endmodule

(* rt_spec="datacenter.computer.v1" *)
module dc_computer(inout wire [1:0] uplink, inout wire [7:0] nvlink);
    genvar g;
    generate for(g=0;g<8;g=g+1) begin:gpus dc_gpu chip(.nvlink(nvlink[g])); end endgenerate
endmodule

(* rt_spec="datacenter.compute_rack.v1" *)
module dc_compute_rack(inout wire [15:0] fabric);
    wire [15:0] nics, front;
    wire [63:0] gpu_links, switch_links;
    dc_nvswitch switching(.nvlink(switch_links));
    dc_panel16 panel(.front(front),.back(fabric));
    genvar c,n,g;
    generate
        for(c=0;c<8;c=c+1) begin:computers
            dc_computer unit(.uplink(nics[c*2+:2]),.nvlink(gpu_links[c*8+:8]));
        end
        for(n=0;n<16;n=n+1) begin:patches
            rt_fiber #(.LENGTH_MM(1000)) cable(.a(nics[n]),.b(front[n]));
        end
        for(g=0;g<64;g=g+1) begin:incidences
            dc_incidence link(.a(gpu_links[g]),.b(switch_links[g]));
        end
    endgenerate
endmodule

(* rt_spec="datacenter.leaf_rack.v1" *)
module dc_leaf_rack #(parameter CONNECTED=64)(inout wire [63:0] down,up);
    wire [63:0] front;
    wire [127:0] p;
    assign up=p[127:64];
    dc_leaf switching(.p(p));
    dc_panel64 panel(.front(front),.back(down));
    genvar i;
    generate for(i=0;i<CONNECTED;i=i+1) begin:patches
        rt_fiber #(.LENGTH_MM(1000)) cable(.a(front[i]),.b(p[i]));
    end endgenerate
endmodule

(* rt_spec="datacenter.spine_rack.v1" *)
module dc_spine_rack(inout wire [63:0] p); dc_spine switching(.p(p)); endmodule
