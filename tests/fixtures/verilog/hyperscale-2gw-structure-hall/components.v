// Source-configured72GPU racks; optical SKU/polarity and NVLink mechanics unknown.
(* blackbox, rt_spec="hyperscale.gpu.v1" *) module hs_gpu(inout wire [17:0] nvlink); endmodule
(* blackbox, rt_spec="hyperscale.asic.v1" *) module hs_asic(inout wire [71:0] nvlink); endmodule
(* blackbox, rt_spec="hyperscale.incidence.v1" *) module hs_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="hyperscale.fiber.v1" *) module rt_fiber #(parameter LENGTH_MM=1500)(inout wire a,b); endmodule
// 32 link-granular 400G downlinks and 32 lane-granular uplink faces of 4 x 100G (bit 4*port+lane).
(* blackbox, rt_spec="hyperscale.leaf.v1" *) module hs_leaf(inout wire [31:0] down, inout wire [127:0] up); endmodule
// One chassis spine: PORTS single-lane 100G ports, internals not modelled.
(* blackbox, rt_spec="hyperscale.spine.v1" *) module hs_spine #(parameter PORTS=1)(inout wire [PORTS-1:0] p); endmodule
// A 4-lane MPO12 cable (leaf patch and trunk): lane k of end a is lane k of end b.
(* blackbox, rt_spec="hyperscale.lane_cable.v1" *) module rt_lane_cable #(parameter LENGTH_MM=1500)(inout wire [3:0] a,b); endmodule
// A single-lane duplex 100G cable (breakout cassette to spine port).
(* blackbox, rt_spec="hyperscale.duplex.v1" *) module rt_duplex #(parameter LENGTH_MM=1500)(inout wire a,b); endmodule
// End-of-row shuffle part: lane y of front face i leaves on back face (i+y) mod 4 at lane position i.
(* blackbox, rt_spec="hyperscale.shuffle.v1" *) module hs_shuffle(inout wire [15:0] front,back); endmodule
// Spine-hall breakout cassette: one 4-lane front face, four single-lane back positions.
(* blackbox, rt_spec="hyperscale.cassette.v1" *) module hs_cassette(inout wire [3:0] front,back); endmodule
(* rt_spec=POSITIONS==72 ? "hyperscale.panel72.v1" : POSITIONS==144 ? "hyperscale.panel144.v1" : POSITIONS==224 ? "hyperscale.panel224.v1" : POSITIONS==226 ? "hyperscale.panel226.v1" : POSITIONS==228 ? "hyperscale.panel228.v1" : POSITIONS==230 ? "hyperscale.panel230.v1" : "hyperscale.panel232.v1" *)
module hs_panel #(parameter POSITIONS=72)(inout wire [POSITIONS-1:0] front,back); endmodule

(* rt_spec="hyperscale.computer.v1" *)
module hs_computer(inout wire [3:0] ethernet, inout wire [71:0] nvlink);
    genvar g;
    generate for(g=0;g<4;g=g+1) begin:gpus
        hs_gpu chip(.nvlink(nvlink[g*18+:18]));
    end endgenerate
endmodule
(* rt_spec="hyperscale.switch_tray.v1" *)
module hs_switch_tray(inout wire [143:0] nvlink);
    genvar a,g;
    generate for(a=0;a<2;a=a+1) begin:asics
        wire [71:0] ports;
        for(g=0;g<72;g=g+1) begin:terminals assign ports[g]=nvlink[2*g+a]; end
        hs_asic chip(.nvlink(ports));
    end endgenerate
endmodule
(* rt_spec="hyperscale.compute_rack.v1" *)
module hs_compute_rack(inout wire [71:0] ethernet);
    wire [1295:0] gpu_ports,switch_ports;
    wire [71:0] nic_ports,front;
    hs_panel panel(.front(front),.back(ethernet));
    // Source expansion orders gb200_tray_s0_0..17 lexicographically. This is
    // logical incidence identity, not an electrical lane or cartridge pinout.
    function integer source_compute_slot(input integer computer);
        begin
            source_compute_slot=computer<2 ? computer : computer>=10 ? computer-8 : computer+8;
        end
    endfunction
    genvar c,s,g,a,n;
    generate
        for(c=0;c<18;c=c+1) begin:computers
            hs_computer unit(.ethernet(nic_ports[c*4+:4]),.nvlink(gpu_ports[c*72+:72]));
        end
        for(s=0;s<9;s=s+1) begin:switches
            hs_switch_tray unit(.nvlink(switch_ports[s*144+:144]));
        end
        for(g=0;g<72;g=g+1) begin:gpus
            for(s=0;s<9;s=s+1) begin:trays
                for(a=0;a<2;a=a+1) begin:ordinals
                    hs_incidence link(.a(gpu_ports[g*18+s*2+a]),.b(switch_ports[s*144+(source_compute_slot(g/4)*4+g%4)*2+a]));
                end
            end
        end
        for(n=0;n<72;n=n+1) begin:patches
            rt_fiber cable(.a(nic_ports[n]),.b(front[n]));
        end
    endgenerate
endmodule
(* rt_spec="hyperscale.leaf_rack.v1" *)
module hs_leaf_rack #(parameter ENDPOINTS=18, OWNERS=2, GROUP=0,
    FIRST=(ENDPOINTS+OWNERS-1-GROUP*2)/OWNERS,
    SECOND=(ENDPOINTS+OWNERS-2-GROUP*2)/OWNERS,
    USED_POSITIONS=4*(FIRST+SECOND),
    // One manufactured panel size serves every rack, including spare positions.
    POSITIONS=4*((ENDPOINTS+OWNERS-1)/OWNERS+(ENDPOINTS+OWNERS-2)/OWNERS))(
    inout wire [USED_POSITIONS-1:0] down, inout wire [1023:0] up);
    wire [POSITIONS-1:0] front,back;
    hs_panel #(.POSITIONS(POSITIONS)) panel(.front(front),.back(back));
    assign down=back[USED_POSITIONS-1:0];
    genvar s,n;
    generate for(s=0;s<8;s=s+1) begin:switches
        localparam USED=s<4 ? FIRST : SECOND;
        localparam OFFSET=s<4 ? s*FIRST : 4*FIRST+(s-4)*SECOND;
        wire [31:0] ports;
        hs_leaf unit(.down(ports),.up(up[s*128+:128]));
        for(n=0;n<USED;n=n+1) begin:patches
            rt_fiber cable(.a(front[OFFSET+n]),.b(ports[n]));
        end
    end endgenerate
endmodule
// A rack holding one chassis spine of PORTS single-lane ports.
(* rt_spec="hyperscale.spine_rack.v1" *)
module hs_spine_rack #(parameter PORTS=1)(inout wire [PORTS-1:0] ports);
    hs_spine #(.PORTS(PORTS)) spine(.p(ports));
endmodule
