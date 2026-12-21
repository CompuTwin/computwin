// GB200 NVL72 reference CLOS composition: four NIC planes, row-local leaves,
// per-plane spine racks. All dimensions are explicit parameters of the design.
// NVL72 rack: trays 0-7 and 8-17 surround nine NVSwitch trays. GPU G (tray*4+g)
// link s*2+l reaches switch tray s port G*2+l: two link ordinals per GPU/tray pair.
// Each plane p owns panel block p*36; its positions follow the source's decimal
// ordering of row-plane ordinals RACK_ORDINAL*36 .. RACK_ORDINAL*36+35.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.compute_rack.v1" : PRODUCT==1 ? "gb200.dual_row.compute_rack.v1" : PRODUCT==2 ? "gb200.4plane_breakout.compute_rack.v1" : PRODUCT==3 ? "gb200.16rack.compute_rack.v1" : PRODUCT==4 ? "gb200.merged_core.compute_rack.v1" : "gb200.aria_800g.compute_rack.v1" *)
module rt_gb200r_compute_rack #(parameter PRODUCT=0,RACK_ORDINAL=0)(inout wire [143:0] fabric);
    localparam RANKED=RACK_ORDINAL*36+36;
    `include "gb200_panel_order.vh"
    localparam [RANKED*6-1:0] RANKS=rt_gb200r_rack_ranks(RANKED);
    wire [143:0] nics,front;
    wire [1295:0] gpu_links,tray_ports;
    rt_gb200r_compute_panel #(.PRODUCT(PRODUCT)) panel(.front(front),.back(fabric));
    genvar t,s,g,l,p,k;
    for(t=0;t<18;t=t+1) begin:computers
        rt_gb200r_computer #(.PRODUCT(PRODUCT)) unit(.uplink(nics[t*8+:8]),.nvlink(gpu_links[t*72+:72]));
    end
    for(s=0;s<9;s=s+1) begin:trays rt_gb200r_nvswitch_tray #(.PRODUCT(PRODUCT)) unit(.p(tray_ports[s*144+:144])); end
    for(g=0;g<72;g=g+1) begin:gpus
        for(s=0;s<9;s=s+1) begin:trays
            for(l=0;l<2;l=l+1) begin:ordinals
                rt_gb200r_incidence #(.PRODUCT(PRODUCT)) link(.a(gpu_links[g*18+s*2+l]),.b(tray_ports[s*144+g*2+l]));
            end
        end
    end
    for(p=0;p<4;p=p+1) begin:planes
        for(t=0;t<18;t=t+1) begin:computers
            for(k=0;k<2;k=k+1) begin:faces
                rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(1000)) cable(
                    .a(nics[t*8+p*2+k]),.b(front[p*36+RANKS[(RACK_ORDINAL*36+t*2+k)*6+:6]]));
            end
        end
    end
endmodule

// Leaf rack K of a row: leaf j=K*LEAVES+l serves plane j%4 at row-plane slot j/4.
// Row-plane ordinal o reaches slot o%SLOTS on port o/SLOTS. Panel blocks follow
// plane order; inside a block, positions follow decimal ordering of o.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.leaf_rack.v1" : PRODUCT==1 ? "gb200.dual_row.leaf_rack.v1" : PRODUCT==2 ? "gb200.4plane_breakout.leaf_rack.v1" : PRODUCT==3 ? "gb200.16rack.leaf_rack.v1" : PRODUCT==4 ? "gb200.merged_core.leaf_rack.v1" : "gb200.aria_800g.leaf_rack.v1" *)
module rt_gb200r_leaf_rack #(parameter PRODUCT=0,RACK_INDEX=0,LEAVES=8,POSITIONS=1,
    ENDPOINTS=1,SLOTS=1,UPLINKS=1)(inout wire [POSITIONS-1:0] down,inout wire [LEAVES*UPLINKS-1:0] up);
    `include "gb200_leaf_order.vh"
    localparam [4*ENDPOINTS*12-1:0] INDEX=rt_gb200r_leaf_index(RACK_INDEX,RACK_INDEX+1);
    wire [POSITIONS-1:0] front;
    wire [LEAVES*128-1:0] ports;
    rt_gb200r_leaf_panel #(.PRODUCT(PRODUCT),.POSITIONS(POSITIONS)) panel(.front(front),.back(down));
    genvar l,u,p,o;
    for(l=0;l<LEAVES;l=l+1) begin:leaves
        rt_gb200r_leaf #(.PRODUCT(PRODUCT)) unit(.p(ports[l*128+:128]));
        for(u=0;u<UPLINKS;u=u+1) begin:uplinks assign up[l*UPLINKS+u]=ports[l*128+64+u]; end
    end
    for(p=0;p<4;p=p+1) begin:planes
        for(o=0;o<ENDPOINTS;o=o+1) begin:endpoints
            if(INDEX[(p*ENDPOINTS+o)*12+:12]!=0) begin:served
                rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(1000)) cable(
                    .a(front[INDEX[(p*ENDPOINTS+o)*12+:12]-1-RACK_INDEX*POSITIONS]),
                    .b(ports[(((o%SLOTS)*4+p)-RACK_INDEX*LEAVES)*128+o/SLOTS]));
            end
        end
    end
endmodule

// Composition instantiating rt_gb200r_spine. Ports: inout [SPINES*128-1:0] p.
// Parameters: PRODUCT=0, SPINES=1.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.spine_rack.v1" : PRODUCT==1 ? "gb200.dual_row.spine_rack.v1" : PRODUCT==2 ? "gb200.4plane_breakout.spine_rack.v1" : PRODUCT==3 ? "gb200.16rack.spine_rack.v1" : PRODUCT==4 ? "gb200.merged_core.spine_rack.v1" : "gb200.aria_800g.spine_rack.v1" *)
module rt_gb200r_spine_rack #(parameter PRODUCT=0,SPINES=1)(inout wire [SPINES*128-1:0] p);
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:spines rt_gb200r_spine #(.PRODUCT(PRODUCT)) unit(.p(p[s*128+:128])); end
endmodule
// Composition instantiating rt_gb200r_hall. Ports: none. Parameters: PRODUCT=0, ROWS=1,
// RACKS=1, LEAF_RACKS=1, LEAVES=8, POSITIONS=1, UPLINKS=1, SPINES=1, TRUNK_MM=1000,
// UPLINK_MM=1000.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.scope.datacenter.v1" : PRODUCT==1 ? "gb200.dual_row.scope.datacenter.v1" : PRODUCT==2 ? "gb200.4plane_breakout.scope.datacenter.v1" : PRODUCT==3 ? "gb200.16rack.scope.datacenter.v1" : PRODUCT==4 ? "gb200.merged_core.scope.datacenter.v1" : "gb200.aria_800g.scope.datacenter.v1" *)
module rt_gb200r_datacenter #(parameter PRODUCT=0,ROWS=1,RACKS=1,LEAF_RACKS=1,LEAVES=8,
    POSITIONS=1,UPLINKS=1,SPINES=1,TRUNK_MM=1000,UPLINK_MM=1000);
    rt_gb200r_hall #(.PRODUCT(PRODUCT),.ROWS(ROWS),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),.LEAVES(LEAVES),
        .POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.SPINES(SPINES),.TRUNK_MM(TRUNK_MM),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule

// Composition instantiating rt_gb200r_compute_rack, rt_gb200r_fiber,
// rt_gb200r_leaf_rack. Ports: inout [LEAF_RACKS*LEAVES*UPLINKS-1:0] up. Parameters:
// PRODUCT=0, RACKS=1, LEAF_RACKS=1, LEAVES=8, POSITIONS=1, UPLINKS=1, TRUNK_MM=1000.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.scope.row.v1" : PRODUCT==1 ? "gb200.dual_row.scope.row.v1" : PRODUCT==2 ? "gb200.4plane_breakout.scope.row.v1" : PRODUCT==3 ? "gb200.16rack.scope.row.v1" : PRODUCT==4 ? "gb200.merged_core.scope.row.v1" : "gb200.aria_800g.scope.row.v1" *)
module rt_gb200r_row #(parameter PRODUCT=0,RACKS=1,LEAF_RACKS=1,LEAVES=8,POSITIONS=1,
    UPLINKS=1,TRUNK_MM=1000)(inout wire [LEAF_RACKS*LEAVES*UPLINKS-1:0] up);
    localparam ENDPOINTS=RACKS*36;
    localparam SLOTS=LEAF_RACKS*LEAVES/4;
    localparam RANKED=ENDPOINTS;
    `include "gb200_panel_order.vh"
    `include "gb200_leaf_order.vh"
    localparam [RANKED*6-1:0] RACK_RANKS=rt_gb200r_rack_ranks(RANKED);
    localparam [4*ENDPOINTS*12-1:0] INDEX=rt_gb200r_leaf_index(0,LEAF_RACKS);
    wire [RACKS*144-1:0] compute_back;
    wire [LEAF_RACKS*POSITIONS-1:0] leaf_back;
    genvar r,k,p,o;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_gb200r_compute_rack #(.PRODUCT(PRODUCT),.RACK_ORDINAL(r)) unit(.fabric(compute_back[r*144+:144]));
    end
    for(k=0;k<LEAF_RACKS;k=k+1) begin:leaf_racks
        rt_gb200r_leaf_rack #(.PRODUCT(PRODUCT),.RACK_INDEX(k),.LEAVES(LEAVES),.POSITIONS(POSITIONS),
            .ENDPOINTS(ENDPOINTS),.SLOTS(SLOTS),.UPLINKS(UPLINKS)) unit(
            .down(leaf_back[k*POSITIONS+:POSITIONS]),.up(up[k*LEAVES*UPLINKS+:LEAVES*UPLINKS]));
    end
    for(p=0;p<4;p=p+1) begin:planes
        for(o=0;o<ENDPOINTS;o=o+1) begin:trunks
            rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(TRUNK_MM)) cable(
                .a(compute_back[(o/36)*144+p*36+RACK_RANKS[o*6+:6]]),
                .b(leaf_back[INDEX[(p*ENDPOINTS+o)*12+:12]-1]));
        end
    end
endmodule

// Composition instantiating rt_gb200r_spine_rack. Ports: inout [SPINES*128-1:0] p.
// Parameters: PRODUCT=0, SPINES=1.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.scope.row.v1" : PRODUCT==1 ? "gb200.dual_row.scope.row.v1" : PRODUCT==2 ? "gb200.4plane_breakout.scope.row.v1" : PRODUCT==3 ? "gb200.16rack.scope.row.v1" : PRODUCT==4 ? "gb200.merged_core.scope.row.v1" : "gb200.aria_800g.scope.row.v1" *)
module rt_gb200r_spine_row #(parameter PRODUCT=0,SPINES=1)(inout wire [SPINES*128-1:0] p);
    rt_gb200r_spine_rack #(.PRODUCT(PRODUCT),.SPINES(SPINES)) rack(.p(p));
endmodule
// Composition instantiating rt_gb200r_spine_row. Ports: inout [SPINES*128-1:0] p.
// Parameters: PLANE_ORDINAL=-1, PRODUCT=0, SPINES=1.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.scope.plane.v1" : PRODUCT==1 ? "gb200.dual_row.scope.plane.v1" : PRODUCT==2 ? "gb200.4plane_breakout.scope.plane.v1" : PRODUCT==3 ? "gb200.16rack.scope.plane.v1" : PRODUCT==4 ? "gb200.merged_core.scope.plane.v1" : "gb200.aria_800g.scope.plane.v1" *)
module rt_gb200r_spine_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0,SPINES=1)(inout wire [SPINES*128-1:0] p);
    rt_gb200r_spine_row #(.PRODUCT(PRODUCT),.SPINES(SPINES)) spine_row(.p(p));
endmodule

// Plane leaves are ordered by (row, slot); uplinks stripe over that plane's spines.
(* rt_spec=PRODUCT==0 ? "gb200.ai_pod_960kw.scope.hall.v1" : PRODUCT==1 ? "gb200.dual_row.scope.hall.v1" : PRODUCT==2 ? "gb200.4plane_breakout.scope.hall.v1" : PRODUCT==3 ? "gb200.16rack.scope.hall.v1" : PRODUCT==4 ? "gb200.merged_core.scope.hall.v1" : "gb200.aria_800g.scope.hall.v1" *)
module rt_gb200r_hall #(parameter PRODUCT=0,ROWS=1,RACKS=1,LEAF_RACKS=1,LEAVES=8,POSITIONS=1,
    UPLINKS=1,SPINES=1,TRUNK_MM=1000,UPLINK_MM=1000);
    localparam ROW_LEAVES=LEAF_RACKS*LEAVES;
    localparam SLOTS=ROW_LEAVES/4;
    if(ROWS<1 || RACKS<1 || RACKS*36>999 || LEAF_RACKS>16 ||  ROW_LEAVES%4!=0 || RACKS*36>SLOTS*64 || UPLINKS>64) begin:invalid_dimensions
        rt_error_gb200_dimensions_exceed_authored_leaf_capacity fail();
    end
    wire [ROWS*ROW_LEAVES*UPLINKS-1:0] up;
    genvar r,p,g,u;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_gb200r_row #(.PRODUCT(PRODUCT),.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),.LEAVES(LEAVES),
            .POSITIONS(POSITIONS),.UPLINKS(UPLINKS),.TRUNK_MM(TRUNK_MM)) row(.up(up[r*ROW_LEAVES*UPLINKS+:ROW_LEAVES*UPLINKS]));
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [SPINES*128-1:0] spine_ports;
        wire [ROWS*SLOTS*UPLINKS-1:0] targets;
        rt_gb200r_spine_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT),.SPINES(SPINES)) plane(.p(spine_ports));
        rt_rotating_tier_ports #(.SOURCES(ROWS*SLOTS),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(UPLINKS),
            .PORTS_PER_DESTINATION(128)) distribution(.source_side(targets),.destination_side(spine_ports));
        for(g=0;g<ROWS*SLOTS;g=g+1) begin:leaves
            for(u=0;u<UPLINKS;u=u+1) begin:uplinks
                rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(UPLINK_MM)) cable(
                    .a(up[(g/SLOTS)*ROW_LEAVES*UPLINKS+((g%SLOTS)*4+p)*UPLINKS+u]),.b(targets[g*UPLINKS+u]));
            end
        end
    end
endmodule

// gb200_nvl72_aria_800g: endpoint NICs cable directly (6m) to per-plane leaf racks;
// each leaf rack and spine rack holds one 288-position panel joined by straight trunks.
// Leaf uplink q=l*UPLINKS+u lands on panel position rank(q), the decimal ordering
// of q in [0,LEAVES*UPLINKS); the spine side uses the same position.
(* rt_spec="gb200.aria_800g.compute_rack.v1" *)
module rt_gb200r_aria_compute_rack(inout wire [143:0] fabric);
    localparam PRODUCT=5;
    wire [1295:0] gpu_links,tray_ports;
    genvar t,s,g,l;
    for(t=0;t<18;t=t+1) begin:computers
        rt_gb200r_computer #(.PRODUCT(PRODUCT)) unit(.uplink(fabric[t*8+:8]),.nvlink(gpu_links[t*72+:72]));
    end
    for(s=0;s<9;s=s+1) begin:trays rt_gb200r_nvswitch_tray #(.PRODUCT(PRODUCT)) unit(.p(tray_ports[s*144+:144])); end
    for(g=0;g<72;g=g+1) begin:gpus
        for(s=0;s<9;s=s+1) begin:trays
            for(l=0;l<2;l=l+1) begin:ordinals
                rt_gb200r_incidence #(.PRODUCT(PRODUCT)) link(.a(gpu_links[g*18+s*2+l]),.b(tray_ports[s*144+g*2+l]));
            end
        end
    end
endmodule

// Composition bound to spec `gb200.aria_800g.leaf_rack.v1` instantiating
// rt_gb200r_fiber, rt_gb200r_leaf, rt_gb200r_leaf_panel. Ports:
// inout [LEAVES*DOWNLINKS-1:0] down; inout [POSITIONS-1:0] back. Parameters: LEAVES=6,
// DOWNLINKS=48, UPLINKS=48, POSITIONS=288, PATCH_MM=1000.
(* rt_spec="gb200.aria_800g.leaf_rack.v1" *)
module rt_gb200r_aria_leaf_rack #(parameter LEAVES=6,DOWNLINKS=48,UPLINKS=48,POSITIONS=288,PATCH_MM=1000)(
    inout wire [LEAVES*DOWNLINKS-1:0] down,inout wire [POSITIONS-1:0] back);
    localparam PRODUCT=5;
    localparam DECIMAL=LEAVES*UPLINKS;
    `include "gb200_decimal_order.vh"
    localparam [DECIMAL*10-1:0] RANKS=rt_gb200r_decimal_ranks(DECIMAL);
    wire [POSITIONS-1:0] front;
    wire [LEAVES*128-1:0] ports;
    rt_gb200r_leaf_panel #(.PRODUCT(PRODUCT),.POSITIONS(POSITIONS)) panel(.front(front),.back(back));
    genvar l,k,u;
    for(l=0;l<LEAVES;l=l+1) begin:leaves
        rt_gb200r_leaf #(.PRODUCT(PRODUCT)) unit(.p(ports[l*128+:128]));
        for(k=0;k<DOWNLINKS;k=k+1) begin:downlinks assign down[l*DOWNLINKS+k]=ports[l*128+k]; end
        for(u=0;u<UPLINKS;u=u+1) begin:uplinks
            rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(PATCH_MM)) cable(
                .a(ports[l*128+64+u]),.b(front[RANKS[(l*UPLINKS+u)*10+:10]]));
        end
    end
endmodule

// Leaf q=g*UPLINKS+u reaches spine (g+u)%SPINES through the shared rotating tier.
(* rt_spec="gb200.aria_800g.spine_rack.v1" *)
module rt_gb200r_aria_spine_rack #(parameter SPINES=8,LEAVES=6,UPLINKS=48,POSITIONS=288,PATCH_MM=1000)(
    inout wire [POSITIONS-1:0] back);
    localparam PRODUCT=5;
    localparam DECIMAL=LEAVES*UPLINKS;
    `include "gb200_decimal_order.vh"
    localparam [DECIMAL*10-1:0] RANKS=rt_gb200r_decimal_ranks(DECIMAL);
    wire [POSITIONS-1:0] front;
    wire [SPINES*128-1:0] ports;
    wire [LEAVES*UPLINKS-1:0] targets;
    rt_gb200r_spine_panel #(.POSITIONS(POSITIONS)) panel(.front(front),.back(back));
    rt_rotating_tier_ports #(.SOURCES(LEAVES),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(UPLINKS),
        .PORTS_PER_DESTINATION(128)) distribution(.source_side(targets),.destination_side(ports));
    genvar s,q;
    for(s=0;s<SPINES;s=s+1) begin:spines rt_gb200r_spine #(.PRODUCT(PRODUCT)) unit(.p(ports[s*128+:128])); end
    for(q=0;q<DECIMAL;q=q+1) begin:uplinks
        rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(PATCH_MM)) cable(.a(front[RANKS[q*10+:10]]),.b(targets[q]));
    end
endmodule

// Composition bound to spec `gb200.aria_800g.scope.plane.v1` instantiating
// rt_gb200r_aria_leaf_rack. Ports: inout [LEAVES*DOWNLINKS-1:0] down;
// inout [POSITIONS-1:0] back. Parameters: PLANE_ORDINAL=-1, LEAVES=6, DOWNLINKS=48,
// UPLINKS=48, POSITIONS=288.
(* rt_spec="gb200.aria_800g.scope.plane.v1" *)
module rt_gb200r_aria_leaf_plane #(parameter PLANE_ORDINAL=-1,LEAVES=6,DOWNLINKS=48,UPLINKS=48,POSITIONS=288)(
    inout wire [LEAVES*DOWNLINKS-1:0] down,inout wire [POSITIONS-1:0] back);
    rt_gb200r_aria_leaf_rack #(.LEAVES(LEAVES),.DOWNLINKS(DOWNLINKS),.UPLINKS(UPLINKS),.POSITIONS(POSITIONS))
        rack(.down(down),.back(back));
endmodule

// Row-plane ordinal o=(rack*18+tray)*2+(nic%2) of plane nic/2 reaches that plane's
// leaf o%LEAVES on port o/LEAVES with one direct cable.
(* rt_spec="gb200.aria_800g.scope.row.v1" *)
module rt_gb200r_aria_row #(parameter RACKS=8,LEAVES=6,DOWNLINKS=48,UPLINKS=48,POSITIONS=288,DIRECT_MM=6000)(
    inout wire [4*POSITIONS-1:0] back);
    localparam PRODUCT=5;
    wire [RACKS*144-1:0] fabric;
    wire [4*LEAVES*DOWNLINKS-1:0] down;
    genvar r,p,o;
    for(r=0;r<RACKS;r=r+1) begin:racks rt_gb200r_aria_compute_rack unit(.fabric(fabric[r*144+:144])); end
    for(p=0;p<4;p=p+1) begin:leaf_planes
        rt_gb200r_aria_leaf_plane #(.PLANE_ORDINAL(p),.LEAVES(LEAVES),.DOWNLINKS(DOWNLINKS),.UPLINKS(UPLINKS),.POSITIONS(POSITIONS))
            plane(.down(down[p*LEAVES*DOWNLINKS+:LEAVES*DOWNLINKS]),.back(back[p*POSITIONS+:POSITIONS]));
    end
    for(p=0;p<4;p=p+1) begin:planes
        for(o=0;o<RACKS*36;o=o+1) begin:endpoints
            rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(DIRECT_MM)) cable(
                .a(fabric[(o/36)*144+((o%36)/2)*8+p*2+o%2]),
                .b(down[p*LEAVES*DOWNLINKS+(o%LEAVES)*DOWNLINKS+o/LEAVES]));
        end
    end
endmodule

// Composition bound to spec `gb200.aria_800g.scope.row.v1` instantiating
// rt_gb200r_aria_spine_rack. Ports: inout [POSITIONS-1:0] back. Parameters: SPINES=8,
// LEAVES=6, UPLINKS=48, POSITIONS=288.
(* rt_spec="gb200.aria_800g.scope.row.v1" *)
module rt_gb200r_aria_spine_row #(parameter SPINES=8,LEAVES=6,UPLINKS=48,POSITIONS=288)(inout wire [POSITIONS-1:0] back);
    rt_gb200r_aria_spine_rack #(.SPINES(SPINES),.LEAVES(LEAVES),.UPLINKS(UPLINKS),.POSITIONS(POSITIONS)) rack(.back(back));
endmodule
// Composition bound to spec `gb200.aria_800g.scope.plane.v1` instantiating
// rt_gb200r_aria_spine_row. Ports: inout [POSITIONS-1:0] back. Parameters:
// PLANE_ORDINAL=-1, SPINES=8, LEAVES=6, UPLINKS=48, POSITIONS=288.
(* rt_spec="gb200.aria_800g.scope.plane.v1" *)
module rt_gb200r_aria_spine_plane #(parameter PLANE_ORDINAL=-1,SPINES=8,LEAVES=6,UPLINKS=48,POSITIONS=288)(inout wire [POSITIONS-1:0] back);
    rt_gb200r_aria_spine_row #(.SPINES(SPINES),.LEAVES(LEAVES),.UPLINKS(UPLINKS),.POSITIONS(POSITIONS)) spine_row(.back(back));
endmodule

// The original evidences one row; leaf and spine panel positions pair 1:1 per plane.
(* rt_spec="gb200.aria_800g.scope.hall.v1" *)
module rt_gb200r_aria_hall #(parameter ROWS=1,RACKS=8,LEAVES=6,DOWNLINKS=48,UPLINKS=48,SPINES=8,
    POSITIONS=288,DIRECT_MM=6000,TRUNK_MM=15000);
    localparam PRODUCT=5;
    if(ROWS!=1 || RACKS<1 || RACKS*36>LEAVES*DOWNLINKS || DOWNLINKS>64 || UPLINKS>64
        || LEAVES*UPLINKS>POSITIONS || LEAVES*UPLINKS>SPINES*128 || POSITIONS>1000) begin:invalid_dimensions
        rt_error_gb200_aria_dimensions_outside_original_evidence fail();
    end
    wire [4*POSITIONS-1:0] leaf_back;
    genvar r,p,k;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_gb200r_aria_row #(.RACKS(RACKS),.LEAVES(LEAVES),.DOWNLINKS(DOWNLINKS),.UPLINKS(UPLINKS),
            .POSITIONS(POSITIONS),.DIRECT_MM(DIRECT_MM)) row(.back(leaf_back));
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [POSITIONS-1:0] spine_back;
        rt_gb200r_aria_spine_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES),.LEAVES(LEAVES),.UPLINKS(UPLINKS),.POSITIONS(POSITIONS))
            plane(.back(spine_back));
        for(k=0;k<LEAVES*UPLINKS;k=k+1) begin:trunks
            rt_gb200r_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(TRUNK_MM)) cable(
                .a(leaf_back[p*POSITIONS+k]),.b(spine_back[k]));
        end
    end
endmodule

// Composition bound to spec `gb200.aria_800g.scope.datacenter.v1` instantiating
// rt_gb200r_aria_hall. Ports: none. Parameters: ROWS=1, RACKS=8, LEAVES=6,
// DOWNLINKS=48, UPLINKS=48, SPINES=8, POSITIONS=288, DIRECT_MM=6000, TRUNK_MM=15000.
(* rt_spec="gb200.aria_800g.scope.datacenter.v1" *)
module rt_gb200r_aria_datacenter #(parameter ROWS=1,RACKS=8,LEAVES=6,DOWNLINKS=48,UPLINKS=48,SPINES=8,
    POSITIONS=288,DIRECT_MM=6000,TRUNK_MM=15000);
    rt_gb200r_aria_hall #(.ROWS(ROWS),.RACKS(RACKS),.LEAVES(LEAVES),.DOWNLINKS(DOWNLINKS),.UPLINKS(UPLINKS),
        .SPINES(SPINES),.POSITIONS(POSITIONS),.DIRECT_MM(DIRECT_MM),.TRUNK_MM(TRUNK_MM)) HALL();
endmodule
