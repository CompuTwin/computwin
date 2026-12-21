// Configured translation of the two named-200MW hyperscale originals. PRODUCT
// selects one original's configured facts: 0 = ai_hyperscale_200mw (two 400G
// MPO12 NICs per tray), 1 = ai_hyperscale_200mw_planar (four 400G MPO8 NICs).
// Inventory, face counts, panel sizes and lengths are source-configured
// RackTwin facts, not vendor products. Each "tray" is the original's 72-GPU
// compute element with 576 NVLink terminals; NVLink rate, lanes, ASIC identity
// and cartridge realization stay unknown. No power fact is authored.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.gpu.v1" : "hyperscale_200mw_planar.gpu.v1" *)
module rt_hs200_gpu #(parameter PRODUCT=0)(inout wire [7:0] nvlink); endmodule
// Black-box leaf cell. Ports: inout [575:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.nvswitch_tray.v1" : "hyperscale_200mw_planar.nvswitch_tray.v1" *)
module rt_hs200_nvswitch_tray #(parameter PRODUCT=0)(inout wire [575:0] p); endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.nvlink_incidence.v1" : "hyperscale_200mw_planar.nvlink_incidence.v1" *)
module rt_hs200_incidence #(parameter PRODUCT=0)(inout wire a,b); endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0, LENGTH_MM=1000.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.fiber.v1" : "hyperscale_200mw_planar.fiber.v1" *)
module rt_hs200_fiber #(parameter PRODUCT=0,LENGTH_MM=1000)(inout wire a,b); endmodule
// Black-box leaf cell. Ports: inout [63:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.leaf.v1" : "hyperscale_200mw_planar.leaf.v1" *)
module rt_hs200_leaf #(parameter PRODUCT=0)(inout wire [63:0] p); endmodule
// Black-box leaf cell. Ports: inout [31:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.spine.v1" : "hyperscale_200mw_planar.spine.v1" *)
module rt_hs200_spine #(parameter PRODUCT=0)(inout wire [31:0] p); endmodule
// Black-box leaf cell. Ports: inout [POSITIONS-1:0] front; inout back. Parameters:
// PRODUCT=0, POSITIONS=16.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.compute_panel.v1" : "hyperscale_200mw_planar.compute_panel.v1" *)
module rt_hs200_compute_panel #(parameter PRODUCT=0,POSITIONS=16)(inout wire [POSITIONS-1:0] front,back); endmodule
// Black-box leaf cell. Ports: inout [29:0] front; inout back. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "hyperscale_200mw.leaf_panel.v1" : "hyperscale_200mw_planar.leaf_panel.v1" *)
module rt_hs200_leaf_panel #(parameter PRODUCT=0)(inout wire [29:0] front,back); endmodule

// One compute element: 72 GPU packages, GPU g owning NVLink terminals 8g..8g+7.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.computer.v1" : "hyperscale_200mw_planar.computer.v1" *)
module rt_hs200_computer #(parameter PRODUCT=0,NICS=2)(inout wire [NICS-1:0] uplink,inout wire [575:0] nvlink);
    genvar g;
    for(g=0;g<72;g=g+1) begin:gpus rt_hs200_gpu #(.PRODUCT(PRODUCT)) chip(.nvlink(nvlink[g*8+:8])); end
endmodule

// Eight compute trays and eight NVLink switch trays with the original's
// full-bipartite pattern: tray t terminal v reaches switch tray v%8 at
// terminal t*72+v/8 (one logical incidence per GPU/switch-tray pair).
// NIC n of tray t patches to panel position n*8+(t+ROT)%8: the original orders
// a rack's eight row ordinals k*8..k*8+7 as decimal strings, which is a
// rotation by ROT (the count of longer-digit ordinals, computed by the row).
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.compute_rack.v1" : "hyperscale_200mw_planar.compute_rack.v1" *)
module rt_hs200_compute_rack #(parameter PRODUCT=0,NICS=2,ROT=0)(inout wire [NICS*8-1:0] fabric);
    wire [NICS*8-1:0] nics,front;
    wire [8*576-1:0] tray_links,switch_ports;
    rt_hs200_compute_panel #(.PRODUCT(PRODUCT),.POSITIONS(NICS*8)) panel(.front(front),.back(fabric));
    genvar t,s,v,n;
    for(t=0;t<8;t=t+1) begin:computers
        rt_hs200_computer #(.PRODUCT(PRODUCT),.NICS(NICS)) unit(.uplink(nics[t*NICS+:NICS]),.nvlink(tray_links[t*576+:576]));
    end
    for(s=0;s<8;s=s+1) begin:trays rt_hs200_nvswitch_tray #(.PRODUCT(PRODUCT)) unit(.p(switch_ports[s*576+:576])); end
    for(t=0;t<8;t=t+1) begin:nvlink
        for(v=0;v<576;v=v+1) begin:ports
            rt_hs200_incidence #(.PRODUCT(PRODUCT)) link(.a(tray_links[t*576+v]),.b(switch_ports[(v%8)*576+t*72+v/8]));
        end
    end
    for(n=0;n<NICS;n=n+1) begin:planes
        for(t=0;t<8;t=t+1) begin:computers
            rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(1000)) cable(.a(nics[t*NICS+n]),.b(front[n*8+(t+ROT)%8]));
        end
    end
endmodule

// One leaf with a 30-position panel. Row-plane ordinal o=j*LEAF_RACKS+L reaches
// leaf port j; its panel position is the decimal-string rank of o among this
// leaf rack's ordinals below ORDINALS. Ports 32..32+UPLINKS-1 face the spines.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.leaf_rack.v1" : "hyperscale_200mw_planar.leaf_rack.v1" *)
module rt_hs200_leaf_rack #(parameter PRODUCT=0,L=0,LEAF_RACKS=6,ORDINALS=176,UPLINKS=30)(
    inout wire [29:0] down,inout wire [UPLINKS-1:0] up);
    // Rank of ordinal o among {x < ORDINALS : x%STEP==L}, ordered as decimal strings.
    function integer rt_hs200_decimal_rank;
        input integer o,l,step,ordinals;
        integer x;
        begin
            rt_hs200_decimal_rank=0;
            for(x=l;x<ordinals;x=x+step)
                if(rt_hs200_decimal_less(x,o)) rt_hs200_decimal_rank=rt_hs200_decimal_rank+1;
        end
    endfunction
    function integer rt_hs200_decimal_less;
        input integer a,b;
        integer pa,pb,da,db,i,done;
        begin
            pa=1; for(i=0;i<9 && pa*10<=a;i=i+1) pa=pa*10;
            pb=1; for(i=0;i<9 && pb*10<=b;i=i+1) pb=pb*10;
            rt_hs200_decimal_less=0; done=0;
            for(i=0;i<10 && !done;i=i+1) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da<db) begin rt_hs200_decimal_less=1; done=1; end
                else if(da>db) done=1;
                else if(pa==1) begin rt_hs200_decimal_less=(pb!=1); done=1; end
                else if(pb==1) done=1;
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    localparam SERVED=(ORDINALS-L+LEAF_RACKS-1)/LEAF_RACKS;
    wire [29:0] front;
    wire [63:0] ports;
    rt_hs200_leaf_panel #(.PRODUCT(PRODUCT)) panel(.front(front),.back(down));
    rt_hs200_leaf #(.PRODUCT(PRODUCT)) leaf(.p(ports));
    genvar j,u;
    for(j=0;j<SERVED;j=j+1) begin:downlinks
        rt_hs200_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(1000)) cable(
            .a(ports[j]),.b(front[rt_hs200_decimal_rank(j*LEAF_RACKS+L,L,LEAF_RACKS,ORDINALS)]));
    end
    for(u=0;u<UPLINKS;u=u+1) begin:uplinks assign up[u]=ports[32+u]; end
endmodule

// Composition instantiating rt_hs200_spine. Ports: inout [31:0] p. Parameters:
// PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "hyperscale_200mw.spine_rack.v1" : "hyperscale_200mw_planar.spine_rack.v1" *)
module rt_hs200_spine_rack #(parameter PRODUCT=0)(inout wire [31:0] p);
    rt_hs200_spine #(.PRODUCT(PRODUCT)) spine(.p(p));
endmodule
