// GB200 NVL72 pod (examples/reference/nvidia/gb200-nvl72/gb200_nvl72.structure.yaml):
// one row of eight NVL72 compute racks and two tier-0 switch racks, four CLOS planes.
// Every compute NIC n has two MPO-8 faces 2n+c, each patched (1 m) to its rack's
// 144-position panel, trunked (6 m) to tier-0 rack n/2 and patched (1 m) to a
// tier-0 switch. Face, panel and switch-port order follow the original's declared
// equivalent (gb200_nvl72.star): plane n owns tier-0 switches 5n..5n+4 and face
// k=2*tray+c of a rack reaches plane switch k%5. The design has no free dimension.
// VARIANT 1 binds the shared cells to gb200_nvl72_aria_800g.star, the same program
// with the Aria switch part and computed panel heights
// (specifications/configured/gb200-nvl72-aria-pod.json). That star states no NVLink
// domain, so its compute rack and row are the rt_gb200p_aria_* modules below.

// Black-box leaf cell bound to spec `gb200.nvl72_pod.patch.v1` (VARIANT 0) or
// `gb200.nvl72_aria_pod.patch.v1` (VARIANT 1). Ports: inout a; inout b.
(* blackbox, rt_spec=VARIANT==0 ? "gb200.nvl72_pod.patch.v1" : "gb200.nvl72_aria_pod.patch.v1" *)
module rt_gb200p_patch #(parameter VARIANT=0)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `gb200.nvl72_pod.trunk.v1` (VARIANT 0) or
// `gb200.nvl72_aria_pod.trunk.v1` (VARIANT 1). Ports: inout a; inout b.
(* blackbox, rt_spec=VARIANT==0 ? "gb200.nvl72_pod.trunk.v1" : "gb200.nvl72_aria_pod.trunk.v1" *)
module rt_gb200p_trunk #(parameter VARIANT=0)(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `gb200.nvl72_pod.nvlink_incidence.v1`. Ports:
// inout a; inout b.
(* blackbox, rt_spec="gb200.nvl72_pod.nvlink_incidence.v1" *)
module rt_gb200p_incidence(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `gb200.nvl72_pod.compute_panel.v1` (VARIANT 0) or
// `gb200.nvl72_aria_pod.compute_panel.v1` (VARIANT 1). Ports:
// inout [143:0] front; inout [143:0] back.
(* blackbox, rt_spec=VARIANT==0 ? "gb200.nvl72_pod.compute_panel.v1" : "gb200.nvl72_aria_pod.compute_panel.v1" *)
module rt_gb200p_compute_panel #(parameter VARIANT=0)(inout wire [143:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.nvl72_pod.switch_panel.v1` (VARIANT 0) or
// `gb200.nvl72_aria_pod.switch_panel.v1` (VARIANT 1). Ports:
// inout [575:0] front; inout [575:0] back.
(* blackbox, rt_spec=VARIANT==0 ? "gb200.nvl72_pod.switch_panel.v1" : "gb200.nvl72_aria_pod.switch_panel.v1" *)
module rt_gb200p_switch_panel #(parameter VARIANT=0)(inout wire [575:0] front,back); endmodule
// Black-box leaf cell bound to spec `gb200.nvl72_pod.t0_switch.v1` (VARIANT 0) or
// `gb200.nvl72_aria_pod.t0_switch.v1` (VARIANT 1). Ports: inout [63:0] p.
(* blackbox, rt_spec=VARIANT==0 ? "gb200.nvl72_pod.t0_switch.v1" : "gb200.nvl72_aria_pod.t0_switch.v1" *)
module rt_gb200p_t0_switch #(parameter VARIANT=0)(inout wire [63:0] p); endmodule

// One tray: four vendor GB200 GPU packages owning 18 NVLink terminals each; eight
// MPO-8 faces (two per NIC).
(* rt_spec="gb200.nvl72_pod.computer.v1" *)
module rt_gb200p_computer(inout wire [7:0] uplink,inout wire [71:0] nvlink);
    genvar g;
    for(g=0;g<4;g=g+1) begin:gpus rt_gb200_gpu chip(.nvlink(nvlink[g*18+:18])); end
endmodule

// One NVLink switch tray wrapping two vendor GB200 NVSwitch ASICs. Configured
// terminal map, not vendor connector wiring: tray terminal 2j+a is ASIC a port j.
(* rt_spec="gb200.nvl72_pod.nvswitch_tray.v1" *)
module rt_gb200p_nvswitch_tray(inout wire [143:0] p);
    genvar a,j;
    for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] nvlink;
        for(j=0;j<72;j=j+1) begin:ports assign nvlink[j]=p[j*2+a]; end
        rt_gb200_nvswitch chip(.nvlink(nvlink));
    end
endmodule

// Compute rack: panel PP1, 18 trays, nine NVLink switch trays. The original's
// full_bipartite template (72 GPUs, 18 NVSwitches, one link per pair): GPU G link
// s*2+l reaches switch tray s terminal G*2+l, i.e. ASIC l of tray s port G.
// Tray t face k patches to panel position t*8+k.
(* rt_spec="gb200.nvl72_pod.gpu_rack.v1" *)
module rt_gb200p_gpu_rack(inout wire [143:0] fabric);
    wire [143:0] nics,front;
    wire [1295:0] gpu_links,tray_ports;
    rt_gb200p_compute_panel #(.VARIANT(0)) PP1(.front(front),.back(fabric));
    genvar t,k,s,g,l;
    for(t=0;t<18;t=t+1) begin:trays
        rt_gb200p_computer unit(.uplink(nics[t*8+:8]),.nvlink(gpu_links[t*72+:72]));
        for(k=0;k<8;k=k+1) begin:faces
            rt_gb200p_patch #(.VARIANT(0)) cable(.a(nics[t*8+k]),.b(front[t*8+k]));
        end
    end
    for(s=0;s<9;s=s+1) begin:nvswitch_trays rt_gb200p_nvswitch_tray unit(.p(tray_ports[s*144+:144])); end
    for(g=0;g<72;g=g+1) begin:gpus
        for(s=0;s<9;s=s+1) begin:nvswitch_trays
            for(l=0;l<2;l=l+1) begin:ordinals
                rt_gb200p_incidence link(.a(gpu_links[g*18+s*2+l]),.b(tray_ports[s*144+g*2+l]));
            end
        end
    end
endmodule

// Tier-0 rack K (VARIANT selects the original's specifications): panel PP1 and
// ten switches; switch i belongs to plane 2K+i/5.
// Panel position q carries compute rack q/72, tray (q/4)%18, NIC 2K+(q/2)%2, face
// q%2. With k=2*tray+face it patches to switch 5*((q/2)%2)+k%5, port
// rack*(k%5==0 ? 8 : 7)+k/5 (eight or seven faces of each rack reach a switch).
(* rt_spec=VARIANT==0 ? "gb200.nvl72_pod.t0_rack.v1" : "gb200.nvl72_aria_pod.t0_rack.v1" *)
module rt_gb200p_t0_rack #(parameter VARIANT=0)(inout wire [575:0] fabric);
    wire [575:0] front;
    wire [639:0] ports;
    rt_gb200p_switch_panel #(.VARIANT(VARIANT)) PP1(.front(front),.back(fabric));
    genvar i,q;
    for(i=0;i<10;i=i+1) begin:t0_sw rt_gb200p_t0_switch #(.VARIANT(VARIANT)) unit(.p(ports[i*64+:64])); end
    for(q=0;q<576;q=q+1) begin:positions
        localparam K=2*((q/4)%18)+q%2;
        localparam SWITCH=5*((q/2)%2)+K%5;
        localparam PORT=(q/72)*(K%5==0 ? 8 : 7)+K/5;
        rt_gb200p_patch #(.VARIANT(VARIANT)) cable(.a(front[q]),.b(ports[SWITCH*64+PORT]));
    end
endmodule

// The original's single row: compute rack r panel back position t*8+2n+c trunks to
// tier-0 rack n/2 panel back position (r*18+t)*4+(n%2)*2+c.
(* rt_spec="gb200.nvl72_pod.scope.row.v1" *)
module rt_gb200p_row;
    wire [1151:0] compute_back,switch_back;
    genvar r,k,e;
    for(r=0;r<8;r=r+1) begin:gpu_racks rt_gb200p_gpu_rack unit(.fabric(compute_back[r*144+:144])); end
    for(k=0;k<2;k=k+1) begin:t0_racks rt_gb200p_t0_rack #(.VARIANT(0)) unit(.fabric(switch_back[k*576+:576])); end
    for(e=0;e<1152;e=e+1) begin:trunks
        rt_gb200p_trunk #(.VARIANT(0)) cable(.a(compute_back[e]),
            .b(switch_back[((e%8)/4)*576+((e/144)*18+(e%144)/8)*4+(e%4)]));
    end
endmodule

// Composition bound to spec `gb200.nvl72_pod.scope.datacenter.v1` instantiating
// rt_gb200p_row. Ports: none.
(* rt_spec="gb200.nvl72_pod.scope.datacenter.v1" *)
module rt_gb200p_datacenter;
    rt_gb200p_row ROW_A();
endmodule

// gb200_nvl72_aria_800g.star tray: eight MPO-8 faces (two 400G breakout legs per
// NIC). The star states no GPU package or NVLink inventory for the tray.
(* rt_spec="gb200.nvl72_aria_pod.computer.v1" *)
module rt_gb200p_aria_computer(inout wire [7:0] uplink); endmodule

// Aria compute rack: panel PP1 and 18 trays; tray t face k patches to panel
// position t*8+k (the star's panel cursor order).
(* rt_spec="gb200.nvl72_aria_pod.gpu_rack.v1" *)
module rt_gb200p_aria_gpu_rack(inout wire [143:0] fabric);
    wire [143:0] nics,front;
    rt_gb200p_compute_panel #(.VARIANT(1)) PP1(.front(front),.back(fabric));
    genvar t,k;
    for(t=0;t<18;t=t+1) begin:trays
        rt_gb200p_aria_computer unit(.uplink(nics[t*8+:8]));
        for(k=0;k<8;k=k+1) begin:faces
            rt_gb200p_patch #(.VARIANT(1)) cable(.a(nics[t*8+k]),.b(front[t*8+k]));
        end
    end
endmodule

// Aria row: the trunk map of rt_gb200p_row over the aria racks.
(* rt_spec="gb200.nvl72_aria_pod.scope.row.v1" *)
module rt_gb200p_aria_row;
    wire [1151:0] compute_back,switch_back;
    genvar r,k,e;
    for(r=0;r<8;r=r+1) begin:gpu_racks rt_gb200p_aria_gpu_rack unit(.fabric(compute_back[r*144+:144])); end
    for(k=0;k<2;k=k+1) begin:t0_racks rt_gb200p_t0_rack #(.VARIANT(1)) unit(.fabric(switch_back[k*576+:576])); end
    for(e=0;e<1152;e=e+1) begin:trunks
        rt_gb200p_trunk #(.VARIANT(1)) cable(.a(compute_back[e]),
            .b(switch_back[((e%8)/4)*576+((e/144)*18+(e%144)/8)*4+(e%4)]));
    end
endmodule

// Datacenter scope containing the single Aria row ROW_A, as configured in
// specifications/configured/gb200-nvl72-aria-pod.json; no additional hardware.
(* rt_spec="gb200.nvl72_aria_pod.scope.datacenter.v1" *)
module rt_gb200p_aria_datacenter;
    rt_gb200p_aria_row ROW_A();
endmodule
