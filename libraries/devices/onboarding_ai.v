// Original05 configured population, partial rows and exact physical face allocation.
(* blackbox, rt_spec="configured.onboarding.ai.gpu.v1" *)
module rt_onboarding_ai_gpu(inout wire nvlink); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.ai.nvswitch.v1`. Ports:
// inout [63:0] nvlink.
(* blackbox, rt_spec="configured.onboarding.ai.nvswitch.v1" *)
module rt_onboarding_ai_nvswitch(inout wire [63:0] nvlink); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.ai.nvlink_incidence.v1`.
// Ports: inout a; inout b.
(* blackbox, rt_spec="configured.onboarding.ai.nvlink_incidence.v1" *)
module rt_onboarding_ai_incidence(inout wire a,b); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.ai.leaf.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.onboarding.ai.leaf.v1" *)
module rt_onboarding_ai_leaf(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.ai.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.onboarding.ai.spine.v1" *)
module rt_onboarding_ai_spine(inout wire [63:0] p); endmodule
// Black-box leaf cell bound to spec `configured.onboarding.ai.core.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.onboarding.ai.core.v1" *)
module rt_onboarding_ai_core(inout wire [63:0] p); endmodule
// Black-box leaf cell. Ports: inout [PORTS-1:0] front; inout back. Parameters:
// PORTS=16.
(* blackbox, rt_spec=PORTS==32 ? "configured.onboarding.ai.panel32.v1" : PORTS==16 ? "configured.onboarding.ai.panel16.v1" : "configured.onboarding.ai.panel8.v1" *)
module rt_onboarding_ai_panel #(parameter PORTS=16)(inout wire [PORTS-1:0] front,back); endmodule
// Composition bound to spec `configured.onboarding.ai.computer.v1` instantiating
// rt_onboarding_ai_gpu. Ports: inout [3:0] p; inout [7:0] nvlink.
(* rt_spec="configured.onboarding.ai.computer.v1" *)
module rt_onboarding_ai_computer(inout wire [3:0] p,inout wire [7:0] nvlink);
    genvar g;
    generate for(g=0;g<8;g=g+1) begin:gpus
        rt_onboarding_ai_gpu chip(.nvlink(nvlink[g]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.compute_rack.v1` instantiating
// rt_onboarding_ai_computer, rt_onboarding_ai_incidence, rt_onboarding_ai_nvswitch,
// rt_onboarding_ai_panel, rt_onboarding_four_fiber. Ports: inout [31:0] p. Parameters:
// PANEL_ROTATION=0.
(* rt_spec="configured.onboarding.ai.compute_rack.v1" *)
module rt_onboarding_ai_compute_rack #(parameter PANEL_ROTATION=0)(inout wire [31:0] p);
    wire [31:0] nics,front;
    wire [63:0] gpu_ports,switch_ports;
    rt_onboarding_ai_panel #(.PORTS(32)) panel(.front(front),.back(p));
    rt_onboarding_ai_nvswitch switching(.nvlink(switch_ports));
    genvar n,k,g;
    generate
        for(n=0;n<8;n=n+1) begin:nodes
            rt_onboarding_ai_computer node(.p(nics[n*4+:4]),.nvlink(gpu_ports[n*8+:8]));
            for(k=0;k<4;k=k+1) begin:patches
                rt_onboarding_four_fiber #(.LENGTH_MM(2000)) cable(.a(nics[n*4+k]),.b(front[k*8+(n+PANEL_ROTATION)%8]));
            end
        end
        for(g=0;g<64;g=g+1) begin:incidences
            rt_onboarding_ai_incidence link(.a(gpu_ports[g]),.b(switch_ports[g]));
        end
    endgenerate
endmodule
// Composition instantiating rt_onboarding_ai_leaf, rt_onboarding_ai_panel,
// rt_onboarding_four_fiber. Ports: inout [ACTIVE-1:0] down; inout [PORTS-1:0] up.
// Parameters: PORTS=16, ACTIVE=16.
(* rt_spec=PORTS==8 ? "configured.onboarding.ai.leaf_rack8.v1" : ACTIVE==8 ? "configured.onboarding.ai.leaf_rack16_partial.v1" : "configured.onboarding.ai.leaf_rack16.v1" *)
module rt_onboarding_ai_leaf_rack #(parameter PORTS=16,ACTIVE=16)(inout wire [ACTIVE-1:0] down,inout wire [PORTS-1:0] up);
    wire [PORTS-1:0] front,back;
    wire [63:0] leaf_p;
    function integer panel_position;
        input integer i;
        begin panel_position=(ACTIVE==8 || i<2)?i:((i>=10)?i-8:i+6); end
    endfunction
    rt_onboarding_ai_panel #(.PORTS(PORTS)) panel(.front(front),.back(back));
    rt_onboarding_ai_leaf leaf(.p(leaf_p));
    assign up=leaf_p[32+:PORTS];
    genvar k;
    generate for(k=0;k<ACTIVE;k=k+1) begin:patches
        assign back[panel_position(k)]=down[k];
        rt_onboarding_four_fiber #(.LENGTH_MM(2000)) cable(.a(front[panel_position(k)]),.b(leaf_p[k]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.plane.v1` instantiating
// rt_onboarding_ai_leaf_rack. Ports: inout [ACTIVE-1:0] down; inout [PORTS-1:0] up.
// Parameters: PLANE_ORDINAL=-1, PORTS=16, ACTIVE=16.
(* rt_spec="configured.onboarding.ai.plane.v1" *)
module rt_onboarding_ai_leaf_plane #(parameter PLANE_ORDINAL=-1,PORTS=16,ACTIVE=16)(inout wire [ACTIVE-1:0] down,inout wire [PORTS-1:0] up);
    rt_onboarding_ai_leaf_rack #(.PORTS(PORTS),.ACTIVE(ACTIVE)) rack(.down(down),.up(up));
endmodule
// Composition bound to spec `configured.onboarding.ai.row.v1` instantiating
// rt_onboarding_ai_compute_rack, rt_onboarding_ai_leaf_plane, rt_onboarding_four_fiber.
// Ports: inout [63:0] up. Parameters: RACKS=2, WIDTH=2.
(* rt_spec="configured.onboarding.ai.row.v1" *)
module rt_onboarding_ai_row #(parameter RACKS=2,WIDTH=2)(inout wire [63:0] up);
    wire [63:0] endpoints,leaves;
    genvar r,p,c;
    generate
        for(r=0;r<RACKS;r=r+1) begin:racks
            // Peer labels p8..p15 sort as p10..p15,p8,p9.
            rt_onboarding_ai_compute_rack #(.PANEL_ROTATION(r==1?6:0)) rack(.p(endpoints[r*32+:32]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_ai_leaf_plane #(.PLANE_ORDINAL(p),.PORTS(WIDTH*8),.ACTIVE(RACKS*8)) plane(.down(leaves[p*16+:RACKS*8]),.up(up[p*16+:WIDTH*8]));
            for(c=0;c<RACKS*8;c=c+1) begin:computers
                rt_onboarding_four_fiber #(.LENGTH_MM(18000)) cable(.a(endpoints[(c/8)*32+p*8+(c%8+((c/8==1)?6:0))%8]),.b(leaves[p*16+c]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.spine_rack.v1` instantiating
// rt_onboarding_ai_spine. Ports: inout [63:0] p.
(* rt_spec="configured.onboarding.ai.spine_rack.v1" *)
module rt_onboarding_ai_spine_rack(inout wire [63:0] p);
    rt_onboarding_ai_spine spine(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.ai.core_rack.v1` instantiating
// rt_onboarding_ai_core. Ports: inout [63:0] p.
(* rt_spec="configured.onboarding.ai.core_rack.v1" *)
module rt_onboarding_ai_core_rack(inout wire [63:0] p);
    rt_onboarding_ai_core core(.p(p));
endmodule
// Composition bound to spec `configured.onboarding.ai.row.v1` instantiating
// rt_onboarding_ai_spine_rack. Ports: inout [127:0] p.
(* rt_spec="configured.onboarding.ai.row.v1" *)
module rt_onboarding_ai_spine_row(inout wire [127:0] p);
    genvar s;
    generate for(s=0;s<2;s=s+1) begin:racks
        rt_onboarding_ai_spine_rack rack(.p(p[s*64+:64]));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.row.v1` instantiating
// rt_onboarding_ai_core_rack. Ports: inout [63:0] p.
(* rt_spec="configured.onboarding.ai.row.v1" *)
module rt_onboarding_ai_core_row(inout wire [63:0] p);
    genvar c;
    generate for(c=0;c<1;c=c+1) begin:racks
        rt_onboarding_ai_core_rack rack(.p(p));
    end endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.plane.v1` instantiating
// rt_onboarding_ai_core_row, rt_onboarding_ai_spine_row. Ports: inout [127:0] spine_p;
// inout [63:0] core_p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.ai.plane.v1" *)
module rt_onboarding_ai_network_plane #(parameter PLANE_ORDINAL=-1)(inout wire [127:0] spine_p,inout wire [63:0] core_p);
    rt_onboarding_ai_spine_row spine_row(.p(spine_p));
    rt_onboarding_ai_core_row core_row(.p(core_p));
endmodule
// Composition bound to spec `configured.onboarding.ai.hall.v1` instantiating
// rt_onboarding_ai_network_plane, rt_onboarding_ai_row. Ports: inout [127:0] leaf_up;
// inout [511:0] spine_p; inout [255:0] core_p. Parameters: RACKS=4, WIDTH=2.
(* rt_spec="configured.onboarding.ai.hall.v1" *)
module rt_onboarding_ai_hall #(parameter RACKS=4,WIDTH=2)(inout wire [127:0] leaf_up,inout wire [511:0] spine_p,inout wire [255:0] core_p);
    genvar r,p;
    generate
        for(r=0;r<(RACKS+WIDTH-1)/WIDTH;r=r+1) begin:rows
            localparam ACTIVE_RACKS=(RACKS-r*WIDTH<WIDTH)?RACKS-r*WIDTH:WIDTH;
            rt_onboarding_ai_row #(.RACKS(ACTIVE_RACKS),.WIDTH(WIDTH)) row(.up(leaf_up[r*64+:64]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_ai_network_plane #(.PLANE_ORDINAL(p)) plane(.spine_p(spine_p[p*128+:128]),.core_p(core_p[p*64+:64]));
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.ai.datacenter.v1` instantiating
// rt_onboarding_ai_hall, rt_onboarding_four_fiber. Ports: none. Parameters:
// GPU_BUDGET=512. Invalid parameters elaborate rt_error_ai_budget_below_one_rack,
// rt_error_ai_population_below_two_hall_four_plane_minimum,
// rt_error_ai_required_racks_exceed_eight_slot_facility.
(* rt_spec="configured.onboarding.ai.datacenter.v1" *)
module rt_onboarding_ai_datacenter #(parameter GPU_BUDGET=512);
    if(GPU_BUDGET<64) begin:invalid_minimum
        rt_error_ai_budget_below_one_rack fail();
    end
    if(GPU_BUDGET>=64 && GPU_BUDGET<128) begin:invalid_hall_coverage
        rt_error_ai_population_below_two_hall_four_plane_minimum fail();
    end
    if(GPU_BUDGET/64>8) begin:invalid_capacity
        rt_error_ai_required_racks_exceed_eight_slot_facility fail();
    end
    // The working bound only keeps invalid elaborations finite; the guards reject them.
    localparam RACKS=GPU_BUDGET<64?1:(GPU_BUDGET/64>8?8:GPU_BUDGET/64);
    localparam WIDTH=(RACKS%2==0 && RACKS/2<=2)?RACKS/2:2;
    localparam HALL0_RACKS=(RACKS+1)/2;
    localparam HALL0_ROWS=(HALL0_RACKS+WIDTH-1)/WIDTH;
    wire [255:0] leaf_up;
    wire [1023:0] spine_p;
    wire [511:0] core_p;
    genvar h,r,p,k,s;
    generate
        for(h=0;h<2;h=h+1) begin:halls
            localparam HALL_RACKS=RACKS/2+((h<RACKS%2)?1:0);
            rt_onboarding_ai_hall #(.RACKS(HALL_RACKS),.WIDTH(WIDTH)) hall(.leaf_up(leaf_up[h*128+:128]),.spine_p(spine_p[h*512+:512]),.core_p(core_p[h*256+:256]));
            for(r=0;r<(HALL_RACKS+WIDTH-1)/WIDTH;r=r+1) begin:rows
                localparam LEAF_ORDINAL=h*HALL0_ROWS+r;
                for(p=0;p<4;p=p+1) begin:planes
                    for(k=0;k<WIDTH*8;k=k+1) begin:uplinks
                        localparam SPINE=(LEAF_ORDINAL+k)%4;
                        localparam SPINE_PORT=LEAF_ORDINAL*WIDTH*2+k/4;
                        rt_onboarding_four_fiber #(.LENGTH_MM(75000)) cable(.a(leaf_up[h*128+r*64+p*16+k]),.b(spine_p[(SPINE/2)*512+p*128+(SPINE%2)*64+SPINE_PORT]));
                    end
                end
            end
        end
        for(p=0;p<4;p=p+1) begin:core_planes
            for(s=0;s<4;s=s+1) begin:spines
                for(k=0;k<32;k=k+1) begin:uplinks
                    rt_onboarding_four_fiber #(.LENGTH_MM(75000)) cable(.a(spine_p[(s/2)*512+p*128+(s%2)*64+32+k]),.b(core_p[((s+k)%2)*256+p*64+s*16+k/2]));
                end
            end
        end
    endgenerate
endmodule
