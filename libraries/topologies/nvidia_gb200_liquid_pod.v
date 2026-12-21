// AI pod liquid structure: per row, NIC k of compute rack r reaches leaf k port r
// through its rack panel position k and leaf panel position k*8+r. Leaf l uplink u
// (q=l*32+u) uses leaf panel position 32+q, spine panel position row*128+q and
// spine u%4 port (row*4+l)*8+u/4. Infrastructure panel racks carry no cables.
(* rt_spec="gb200.ai_pod_liquid.compute_rack.v1" *)
module rt_gb200l_compute_rack #(parameter PATCH_MM=4000)(inout wire [7:0] back);
    wire [7:0] front;
    wire [3:0] nics;
    rt_gb200l_panel_mpo8_8 PP1(.front(front),.back(back));
    rt_gb200l_node node0(.nic(nics));
    genvar k;
    for(k=0;k<4;k=k+1) begin:patches
        rt_gb200l_fiber #(.LENGTH_MM(PATCH_MM)) cable(.a(nics[k]),.b(front[k]));
    end
endmodule

// Composition bound to spec `gb200.ai_pod_liquid.leaf_rack.v1` instantiating
// rt_gb200l_fiber, rt_gb200l_leaf, rt_gb200l_panel_mpo8_256. Ports: inout [255:0] back.
// Parameters: RACKS=8, PATCH_MM=4000, UPLINK_PATCH_MM=20000.
(* rt_spec="gb200.ai_pod_liquid.leaf_rack.v1" *)
module rt_gb200l_leaf_rack #(parameter RACKS=8,PATCH_MM=4000,UPLINK_PATCH_MM=20000)(inout wire [255:0] back);
    wire [255:0] front;
    wire [255:0] ports;
    rt_gb200l_panel_mpo8_256 PP1(.front(front),.back(back));
    genvar l,r,u;
    for(l=0;l<4;l=l+1) begin:leaves
        rt_gb200l_leaf unit(.p(ports[l*64+:64]));
        for(r=0;r<RACKS;r=r+1) begin:downlinks
            rt_gb200l_fiber #(.LENGTH_MM(PATCH_MM)) cable(.a(ports[l*64+r]),.b(front[l*RACKS+r]));
        end
        for(u=0;u<32;u=u+1) begin:uplinks
            rt_gb200l_fiber #(.LENGTH_MM(UPLINK_PATCH_MM)) cable(.a(ports[l*64+32+u]),.b(front[32+l*32+u]));
        end
    end
endmodule

// Composition bound to spec `gb200.ai_pod_liquid.spine_rack.v1` instantiating
// rt_gb200l_fiber, rt_gb200l_panel_mpo8_256, rt_gb200l_spine. Ports:
// inout [255:0] back. Parameters: ROWS=2, PATCH_MM=20000.
(* rt_spec="gb200.ai_pod_liquid.spine_rack.v1" *)
module rt_gb200l_spine_rack #(parameter ROWS=2,PATCH_MM=20000)(inout wire [255:0] back);
    wire [255:0] front;
    wire [255:0] ports;
    rt_gb200l_panel_mpo8_256 PP1(.front(front),.back(back));
    genvar s,g,u;
    for(s=0;s<4;s=s+1) begin:spines rt_gb200l_spine unit(.p(ports[s*64+:64])); end
    for(g=0;g<ROWS*4;g=g+1) begin:leaves
        for(u=0;u<32;u=u+1) begin:uplinks
            rt_gb200l_fiber #(.LENGTH_MM(PATCH_MM)) cable(.a(front[g*32+u]),.b(ports[(u%4)*64+g*8+u/4]));
        end
    end
endmodule

// Composition bound to spec `gb200.ai_pod_liquid.mmr_rack.v1` instantiating
// rt_gb200l_panel_mpo24_36. Ports: none.
(* rt_spec="gb200.ai_pod_liquid.mmr_rack.v1" *)
module rt_gb200l_mmr_rack;
    wire [35:0] front,back;
    rt_gb200l_panel_mpo24_36 P1(.front(front),.back(back));
endmodule
// Composition bound to spec `gb200.ai_pod_liquid.hda_rack.v1` instantiating
// rt_gb200l_panel_mpo24_18, rt_gb200l_panel_mpo24_36. Ports: none.
(* rt_spec="gb200.ai_pod_liquid.hda_rack.v1" *)
module rt_gb200l_hda_rack;
    wire [35:0] mmr_front,mmr_back;
    wire [17:0] a_front,a_back,b_front,b_back;
    rt_gb200l_panel_mpo24_36 P1_MMR(.front(mmr_front),.back(mmr_back));
    rt_gb200l_panel_mpo24_18 P1_A(.front(a_front),.back(a_back));
    rt_gb200l_panel_mpo24_18 P1_B(.front(b_front),.back(b_back));
endmodule
// Composition bound to spec `gb200.ai_pod_liquid.eda_rack.v1` instantiating
// rt_gb200l_panel_mpo24_18. Ports: none.
(* rt_spec="gb200.ai_pod_liquid.eda_rack.v1" *)
module rt_gb200l_eda_rack;
    wire [17:0] front,back;
    rt_gb200l_panel_mpo24_18 P1(.front(front),.back(back));
endmodule

// Composition bound to spec `gb200.ai_pod_liquid.scope.row.v1` instantiating
// rt_gb200l_compute_rack, rt_gb200l_fiber, rt_gb200l_leaf_rack. Ports:
// inout [127:0] up. Parameters: RACKS=8, TRUNK_MM=4000.
(* rt_spec="gb200.ai_pod_liquid.scope.row.v1" *)
module rt_gb200l_row #(parameter RACKS=8,TRUNK_MM=4000)(inout wire [127:0] up);
    wire [RACKS*8-1:0] compute_back;
    wire [255:0] leaf_back;
    genvar r,k,q;
    for(r=0;r<RACKS;r=r+1) begin:racks rt_gb200l_compute_rack unit(.back(compute_back[r*8+:8])); end
    rt_gb200l_leaf_rack #(.RACKS(RACKS)) leaf_rack(.back(leaf_back));
    for(r=0;r<RACKS;r=r+1) begin:trunks
        for(k=0;k<4;k=k+1) begin:nics
            rt_gb200l_fiber #(.LENGTH_MM(TRUNK_MM)) cable(.a(compute_back[r*8+k]),.b(leaf_back[k*RACKS+r]));
        end
    end
    for(q=0;q<128;q=q+1) begin:uplinks assign up[q]=leaf_back[32+q]; end
endmodule

// Composition bound to spec `gb200.ai_pod_liquid.scope.row.v1` instantiating
// rt_gb200l_spine_rack. Ports: inout [255:0] back.
(* rt_spec="gb200.ai_pod_liquid.scope.row.v1" *)
module rt_gb200l_spine_row(inout wire [255:0] back);
    rt_gb200l_spine_rack SPINE_RACK(.back(back));
endmodule

// The original authors exactly two rows of eight compute racks and one spine rack.
(* rt_spec="gb200.ai_pod_liquid.scope.datacenter.v1" *)
module rt_gb200l_pod #(parameter RACKS=8,TRUNK_MM=20000);
    if(RACKS<1 || RACKS>8) begin:invalid_dimensions
        rt_error_gb200_liquid_racks_exceed_authored_leaf_panel fail();
    end
    wire [255:0] spine_back;
    wire [127:0] up_a,up_b;
    rt_gb200l_mmr_rack MMR();
    rt_gb200l_hda_rack HDA();
    rt_gb200l_eda_rack EDA_ROW_A();
    rt_gb200l_eda_rack EDA_ROW_B();
    rt_gb200l_spine_row SPINE_ROW(.back(spine_back));
    rt_gb200l_row #(.RACKS(RACKS)) ROW_A(.up(up_a));
    rt_gb200l_row #(.RACKS(RACKS)) ROW_B(.up(up_b));
    genvar q;
    for(q=0;q<128;q=q+1) begin:trunks
        rt_gb200l_fiber #(.LENGTH_MM(TRUNK_MM)) row_a(.a(up_a[q]),.b(spine_back[q]));
        rt_gb200l_fiber #(.LENGTH_MM(TRUNK_MM)) row_b(.a(up_b[q]),.b(spine_back[128+q]));
    end
endmodule
