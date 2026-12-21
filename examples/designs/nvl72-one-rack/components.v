// Authored GB200/Aria configuration. No runtime conversion or vendor pinout claim.
(* blackbox, rt_spec="configured.nvl72.nic800.v1" *) module nvl_nic(inout wire [1:0] fabric); endmodule
(* blackbox, rt_spec="configured.nvl72.aria_leaf.v1" *) module nvl_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="configured.nvl72.aria_spine.v1" *) module nvl_spine(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="configured.nvl72.fiber1000.v1" *) module nvl_patch(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.nvl72.fiber6000.v1" *) module nvl_direct(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.nvl72.fiber15000.v1" *) module nvl_trunk(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.nvl72.incidence.v1" *) module nvl_incidence(inout wire a,b); endmodule

(* rt_spec="configured.nvl72.compute.v1" *)
module nvl_compute(inout wire [7:0] ethernet, inout wire [71:0] nvlink);
    genvar g,c,n;
    generate
        for(g=0;g<4;g=g+1) begin:gpus
            rt_gb200_gpu chip(.nvlink(nvlink[g*18 +:18]));
        end
        for(c=0;c<2;c=c+1) begin:cpus
            rt_gb200_grace_cpu chip();
        end
        for(n=0;n<4;n=n+1) begin:nics
            nvl_nic nic(.fabric(ethernet[n*2 +:2]));
        end
    endgenerate
endmodule

(* rt_spec="configured.nvl72.nvswitch_tray.v1" *)
module nvl_switch_tray(inout wire [143:0] nvlink);
    genvar a,g;
    generate for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] local_ports;
        for(g=0;g<72;g=g+1) begin:terminals
            assign local_ports[g]=nvlink[2*g+a];
        end
        rt_gb200_nvswitch chip(.nvlink(local_ports));
    end endgenerate
endmodule

(* rt_spec="configured.nvl72.compute_rack.v1" *)
module nvl_compute_rack(inout wire [143:0] ethernet);
    wire [1295:0] gpu_ports,switch_ports;
    nvl_compute gb200_tray_s0_0(.ethernet(ethernet[0 +:8]), .nvlink(gpu_ports[0 +:72]));
    nvl_compute gb200_tray_s0_1(.ethernet(ethernet[8 +:8]), .nvlink(gpu_ports[72 +:72]));
    nvl_compute gb200_tray_s0_2(.ethernet(ethernet[16 +:8]), .nvlink(gpu_ports[144 +:72]));
    nvl_compute gb200_tray_s0_3(.ethernet(ethernet[24 +:8]), .nvlink(gpu_ports[216 +:72]));
    nvl_compute gb200_tray_s0_4(.ethernet(ethernet[32 +:8]), .nvlink(gpu_ports[288 +:72]));
    nvl_compute gb200_tray_s0_5(.ethernet(ethernet[40 +:8]), .nvlink(gpu_ports[360 +:72]));
    nvl_compute gb200_tray_s0_6(.ethernet(ethernet[48 +:8]), .nvlink(gpu_ports[432 +:72]));
    nvl_compute gb200_tray_s0_7(.ethernet(ethernet[56 +:8]), .nvlink(gpu_ports[504 +:72]));
    nvl_compute gb200_tray_s2_0(.ethernet(ethernet[64 +:8]), .nvlink(gpu_ports[576 +:72]));
    nvl_compute gb200_tray_s2_1(.ethernet(ethernet[72 +:8]), .nvlink(gpu_ports[648 +:72]));
    nvl_compute gb200_tray_s2_2(.ethernet(ethernet[80 +:8]), .nvlink(gpu_ports[720 +:72]));
    nvl_compute gb200_tray_s2_3(.ethernet(ethernet[88 +:8]), .nvlink(gpu_ports[792 +:72]));
    nvl_compute gb200_tray_s2_4(.ethernet(ethernet[96 +:8]), .nvlink(gpu_ports[864 +:72]));
    nvl_compute gb200_tray_s2_5(.ethernet(ethernet[104 +:8]), .nvlink(gpu_ports[936 +:72]));
    nvl_compute gb200_tray_s2_6(.ethernet(ethernet[112 +:8]), .nvlink(gpu_ports[1008 +:72]));
    nvl_compute gb200_tray_s2_7(.ethernet(ethernet[120 +:8]), .nvlink(gpu_ports[1080 +:72]));
    nvl_compute gb200_tray_s2_8(.ethernet(ethernet[128 +:8]), .nvlink(gpu_ports[1152 +:72]));
    nvl_compute gb200_tray_s2_9(.ethernet(ethernet[136 +:8]), .nvlink(gpu_ports[1224 +:72]));
    nvl_switch_tray nvswitch_tray_s1_0(.nvlink(switch_ports[0 +:144]));
    nvl_switch_tray nvswitch_tray_s1_1(.nvlink(switch_ports[144 +:144]));
    nvl_switch_tray nvswitch_tray_s1_2(.nvlink(switch_ports[288 +:144]));
    nvl_switch_tray nvswitch_tray_s1_3(.nvlink(switch_ports[432 +:144]));
    nvl_switch_tray nvswitch_tray_s1_4(.nvlink(switch_ports[576 +:144]));
    nvl_switch_tray nvswitch_tray_s1_5(.nvlink(switch_ports[720 +:144]));
    nvl_switch_tray nvswitch_tray_s1_6(.nvlink(switch_ports[864 +:144]));
    nvl_switch_tray nvswitch_tray_s1_7(.nvlink(switch_ports[1008 +:144]));
    nvl_switch_tray nvswitch_tray_s1_8(.nvlink(switch_ports[1152 +:144]));
    genvar g,s,a;
    generate for(g=0;g<72;g=g+1) begin:gpus
        for(s=0;s<9;s=s+1) begin:trays
            for(a=0;a<2;a=a+1) begin:ordinals
                nvl_incidence link(.a(gpu_ports[g*18+s*2+a]), .b(switch_ports[s*144+g*2+a]));
            end
        end
    end endgenerate
endmodule

// Source panel positions are ordered by decimal mate ordinal, lexicographically.
// This exact bounded ordering applies to the 36/72 positions in these projects.
(* rt_spec=UPLINKS == 6 ? "configured.nvl72.leaf_rack36.v1" : "configured.nvl72.leaf_rack72.v1" *)
module nvl_leaf_rack #(parameter UPLINKS=6)(inout wire [767:0] ports, inout wire [6*UPLINKS-1:0] trunks);
    wire [6*UPLINKS-1:0] front;
    nvl_panel pp1(.front(front),.back(trunks));
    nvl_leaf leaf0(.p(ports[0 +:128]));
    nvl_leaf leaf1(.p(ports[128 +:128]));
    nvl_leaf leaf2(.p(ports[256 +:128]));
    nvl_leaf leaf3(.p(ports[384 +:128]));
    nvl_leaf leaf4(.p(ports[512 +:128]));
    nvl_leaf leaf5(.p(ports[640 +:128]));
    function integer panel_index(input integer ordinal);
        integer first,limit;
        begin
            first = ordinal<10 ? ordinal : ordinal/10;
            limit = 10*first < 6*UPLINKS ? 10*first : 6*UPLINKS;
            panel_index = first + (limit>10 ? limit-10 : 0) + (ordinal<10 ? 0 : 1+ordinal%10);
        end
    endfunction
    genvar l,u;
    generate for(l=0;l<6;l=l+1) begin:leaves
        for(u=0;u<UPLINKS;u=u+1) begin:uplinks
            nvl_patch patch(.a(ports[l*128+64+u]),.b(front[panel_index(l*UPLINKS+u)]));
        end
    end endgenerate
endmodule

(* rt_spec=UPLINKS == 6 ? "configured.nvl72.spine_rack36.v1" : "configured.nvl72.spine_rack72.v1" *)
module nvl_spine_rack #(parameter UPLINKS=6)(inout wire [6*UPLINKS-1:0] trunks);
    wire [1023:0] ports;
    wire [6*UPLINKS-1:0] front;
    nvl_panel pp1(.front(front),.back(trunks));
    nvl_spine spine0(.p(ports[0 +:128]));
    nvl_spine spine1(.p(ports[128 +:128]));
    nvl_spine spine2(.p(ports[256 +:128]));
    nvl_spine spine3(.p(ports[384 +:128]));
    nvl_spine spine4(.p(ports[512 +:128]));
    nvl_spine spine5(.p(ports[640 +:128]));
    nvl_spine spine6(.p(ports[768 +:128]));
    nvl_spine spine7(.p(ports[896 +:128]));
    function integer panel_index(input integer ordinal);
        integer first,limit;
        begin
            first = ordinal<10 ? ordinal : ordinal/10;
            limit = 10*first < 6*UPLINKS ? 10*first : 6*UPLINKS;
            panel_index = first + (limit>10 ? limit-10 : 0) + (ordinal<10 ? 0 : 1+ordinal%10);
        end
    endfunction
    // Rotated round robin retains source-owner offset even when fanout is not
    // divisible by spine count. Destination ports count earlier owners exactly.
    function integer spine_port(input integer leaf, input integer offset);
        integer previous,spine,residue;
        begin
            spine = (leaf+offset)%8;
            spine_port=offset/8;
            for(previous=0;previous<leaf;previous=previous+1) begin
                residue=(spine+8-previous)%8;
                spine_port=spine_port+UPLINKS/8+(residue<UPLINKS%8 ? 1 : 0);
            end
        end
    endfunction
    genvar l,u;
    generate for(l=0;l<6;l=l+1) begin:leaves
        for(u=0;u<UPLINKS;u=u+1) begin:uplinks
            nvl_patch patch(.a(front[panel_index(l*UPLINKS+u)]),.b(ports[((l+u)%8)*128+spine_port(l,u)]));
        end
    end endgenerate
endmodule

(* rt_spec="configured.nvl72.scope.plane.v1" *)
module nvl_leaf_plane #(parameter PLANE_ORDINAL=-1,UPLINKS=6)(inout wire [767:0] ports, inout wire [6*UPLINKS-1:0] trunks);
    nvl_leaf_rack #(.UPLINKS(UPLINKS)) LEAF_RACK_0(.ports(ports),.trunks(trunks));
endmodule
(* rt_spec="configured.nvl72.scope.row.v1" *)
module nvl_spine_row #(parameter UPLINKS=6)(inout wire [6*UPLINKS-1:0] trunks);
    nvl_spine_rack #(.UPLINKS(UPLINKS)) SPINE_RACK_0(.trunks(trunks));
endmodule
(* rt_spec="configured.nvl72.scope.plane.v1" *)
module nvl_spine_plane #(parameter PLANE_ORDINAL=-1,UPLINKS=6)(inout wire [6*UPLINKS-1:0] trunks);
    nvl_spine_row #(.UPLINKS(UPLINKS)) SPINE_ROW(.trunks(trunks));
endmodule
