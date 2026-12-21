// Parametric structured leaf-spine site shared by three legacy Starlark sources
// (RT-ARCH-381). VARIANT selects one authored source; every other value fires
// rt_error_structured_leaf_spine_variant.
//   0  examples/edge/edge_modular_90kw.star
//   1  examples/reference/nvidia/gb200-nvl72/ai_pod_960kw_16racks_liquid.star
//   2  examples/enterprise/enterprise_240kw_20racks_air.star
// Each source authors: two rows of empty compute racks, four panel frames
// (MMR, HDA, two EDA), MPO24 backbone trunks between panel backs, four leaves
// and two spines, one compute per rack cabled to a leaf, and leaf uplinks.
// The compute is not placed in its rack: the sources assign no rack ownership.
// Panel fronts are exposed unconnected; the sources patch nothing to them.

// Ordinary row scope; RT_ROW names it. It adds no hardware.
module rt_sls_row #(parameter VARIANT=-1, RACKS=0)();
    genvar k;
    for (k=0; k<RACKS; k=k+1) begin : racks
        rt_sls_rack #(.VARIANT(VARIANT)) rack();
    end
endmodule

// Each wrapper selects the selected source's product by a case generate; a
// dimension that differs from that product fires the same named guard.
module rt_sls_rack #(parameter VARIANT=-1)();
    generate case (VARIANT)
        0: begin : edge rt_sls_edge_compute_rack u(); end
        1: begin : pod rt_sls_pod_compute_rack u(); end
        2: begin : ent rt_sls_ent_compute_rack u(); end
        default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
    endcase endgenerate
endmodule

// W is the computer's cabled attachment width (one per patched connector group).
module rt_sls_computer #(parameter VARIANT=-1, W=1)(inout wire [W-1:0] b);
    generate
        if (W != (VARIANT==1 ? 8 : 1)) begin : invalid_width rt_error_structured_leaf_spine_variant fail(); end
        case (VARIANT)
            0: begin : edge rt_sls_edge_computer u(.b(b)); end
            1: begin : pod rt_sls_pod_computer u(.b(b)); end
            2: begin : ent rt_sls_ent_computer u(.b(b)); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// SPINE=0 selects the leaf product, SPINE=1 the spine product.
module rt_sls_switch #(parameter VARIANT=-1, SPINE=0, PORTS=0)(inout wire [PORTS-1:0] p);
    localparam EXPECTED = SPINE==0 ? (VARIANT==0 ? 52 : VARIANT==1 ? 64 : 56) : (VARIANT==0 ? 32 : 64);
    generate
        if (PORTS != EXPECTED || (SPINE != 0 && SPINE != 1)) begin : invalid_ports rt_error_structured_leaf_spine_variant fail(); end
        case (VARIANT*2+SPINE)
            0: begin : edge rt_sls_edge_leaf u(.p(p)); end
            1: begin : edge rt_sls_edge_spine u(.p(p)); end
            2: begin : pod rt_sls_pod_leaf u(.p(p)); end
            3: begin : pod rt_sls_pod_spine u(.p(p)); end
            4: begin : ent rt_sls_ent_leaf u(.p(p)); end
            5: begin : ent rt_sls_ent_spine u(.p(p)); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// ROLE: 0 compute-leaf patch, 1 leaf-spine patch, 2 MMR-HDA trunk, 3 HDA-EDA trunk.
module rt_sls_cable #(parameter VARIANT=-1, ROLE=-1)(inout wire a,b);
    generate
        if (ROLE<0 || ROLE>3) begin : invalid_role rt_error_structured_leaf_spine_variant fail(); end
        case (VARIANT*4+ROLE)
            0: begin : edge rt_sls_edge_down_cable u(.a(a),.b(b)); end
            1: begin : edge rt_sls_edge_up_cable u(.a(a),.b(b)); end
            2: begin : edge rt_sls_edge_trunk_mmr_cable u(.a(a),.b(b)); end
            3: begin : edge rt_sls_edge_trunk_row_cable u(.a(a),.b(b)); end
            4: begin : pod rt_sls_pod_down_cable u(.a(a),.b(b)); end
            5: begin : pod rt_sls_pod_up_cable u(.a(a),.b(b)); end
            6: begin : pod rt_sls_pod_trunk_mmr_cable u(.a(a),.b(b)); end
            7: begin : pod rt_sls_pod_trunk_row_cable u(.a(a),.b(b)); end
            8: begin : ent rt_sls_ent_down_cable u(.a(a),.b(b)); end
            9: begin : ent rt_sls_ent_up_cable u(.a(a),.b(b)); end
            10: begin : ent rt_sls_ent_trunk_mmr_cable u(.a(a),.b(b)); end
            11: begin : ent rt_sls_ent_trunk_row_cable u(.a(a),.b(b)); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// MMR frame selects the authored panel in specifications/configured/structured-leaf-spine.json.
// N is 6, 36 or 12 for VARIANT 0, 1 or 2, matching the device interface.
module rt_sls_mmr_frame #(parameter VARIANT=-1, N=0)(inout wire [N-1:0] front,back);
    generate
        if (N != (VARIANT==0 ? 6 : VARIANT==1 ? 36 : 12)) begin : invalid_positions rt_error_structured_leaf_spine_variant fail(); end
        case (VARIANT)
            0: begin : edge rt_sls_edge_mmr_frame u(.mmr_front(front),.mmr_back(back)); end
            1: begin : pod rt_sls_pod_mmr_frame u(.mmr_front(front),.mmr_back(back)); end
            2: begin : ent rt_sls_ent_mmr_frame u(.mmr_front(front),.mmr_back(back)); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// HDA frame composes one MMR panel and two row panels from
// specifications/configured/structured-leaf-spine.json; NM is 6/36/12 and NR is
// 6/18/6 for VARIANT 0/1/2. Front and back ordering matches those device ports.
module rt_sls_hda_frame #(parameter VARIANT=-1, NM=0, NR=0)(
    inout wire [NM-1:0] mmr_front,mmr_back, inout wire [2*NR-1:0] row_front,row_back
);
    generate
        if (NM != (VARIANT==0 ? 6 : VARIANT==1 ? 36 : 12) || NR != (VARIANT==1 ? 18 : 6)) begin : invalid_positions
            rt_error_structured_leaf_spine_variant fail();
        end
        case (VARIANT)
            0: begin : edge rt_sls_edge_hda_frame u(.mmr_front(mmr_front),.mmr_back(mmr_back),
                .row0_front(row_front[0+:NR]),.row0_back(row_back[0+:NR]),
                .row1_front(row_front[NR+:NR]),.row1_back(row_back[NR+:NR])); end
            1: begin : pod rt_sls_pod_hda_frame u(.mmr_front(mmr_front),.mmr_back(mmr_back),
                .row0_front(row_front[0+:NR]),.row0_back(row_back[0+:NR]),
                .row1_front(row_front[NR+:NR]),.row1_back(row_back[NR+:NR])); end
            2: begin : ent rt_sls_ent_hda_frame u(.mmr_front(mmr_front),.mmr_back(mmr_back),
                .row0_front(row_front[0+:NR]),.row0_back(row_back[0+:NR]),
                .row1_front(row_front[NR+:NR]),.row1_back(row_back[NR+:NR])); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// EDA frame selects the row panel in specifications/configured/structured-leaf-spine.json.
// N is 6, 18 or 6 for VARIANT 0, 1 or 2, matching the device interface.
module rt_sls_eda_frame #(parameter VARIANT=-1, N=0)(inout wire [N-1:0] front,back);
    generate
        if (N != (VARIANT==1 ? 18 : 6)) begin : invalid_positions rt_error_structured_leaf_spine_variant fail(); end
        case (VARIANT)
            0: begin : edge rt_sls_edge_eda_frame u(.row_front(front),.row_back(back)); end
            1: begin : pod rt_sls_pod_eda_frame u(.row_front(front),.row_back(back)); end
            2: begin : ent rt_sls_ent_eda_frame u(.row_front(front),.row_back(back)); end
            default: begin : invalid rt_error_structured_leaf_spine_variant fail(); end
        endcase
    endgenerate
endmodule

// Exposed ports are the unpatched panel fronts. MMR_POSITIONS and ROW_POSITIONS
// must equal the selected source's panel positions; the frames reject others.
module rt_structured_leaf_spine #(
    parameter VARIANT=-1,
    MMR_POSITIONS=(VARIANT==0 ? 6 : VARIANT==1 ? 36 : VARIANT==2 ? 12 : 1),
    ROW_POSITIONS=(VARIANT==0 ? 6 : VARIANT==1 ? 18 : VARIANT==2 ? 6 : 1)
)(
    inout wire [MMR_POSITIONS-1:0] mmr_front, hda_mmr_front,
    inout wire [2*ROW_POSITIONS-1:0] hda_row_front, eda_front
);
    // Source constants: racks per row, cabled attachments per computer, leaf
    // and spine port counts, uplinks per leaf and the first leaf uplink port.
    localparam RACKS_PER_ROW = VARIANT==0 ? 6 : VARIANT==1 ? 8 : 10;
    localparam RACKS = 2*RACKS_PER_ROW;
    localparam W = VARIANT==1 ? 8 : 1;
    localparam LEAF_PORTS = VARIANT==0 ? 52 : VARIANT==1 ? 64 : 56;
    localparam SPINE_PORTS = VARIANT==0 ? 32 : 64;
    localparam UPLINKS = VARIANT==0 ? 4 : VARIANT==1 ? 32 : 8;
    localparam UPLINK_BASE = VARIANT==1 ? 32 : 48;

    // Source rack_to_leaf / leaf_down_idx assignment of compute rack i,
    // attachment k (nic-major, MPO8 group minor for VARIANT 1).
    function integer down_leaf(input integer v, input integer i);
        down_leaf = v==0 ? (i<8 ? i/2 : i-8) : v==1 ? i/4 : i/5;
    endfunction
    function integer down_port(input integer v, input integer i, input integer k);
        down_port = v==0 ? (i<8 ? i%2 : 2) : v==1 ? (i%4)*8+k : i%5;
    endfunction
    // Source uplink loop: leaf uplink u reaches spine up_spine at port up_port.
    function integer up_spine(input integer v, input integer u);
        up_spine = v==0 ? u/2 : v==1 ? u%2 : u/4;
    endfunction
    function integer up_port(input integer v, input integer l, input integer u);
        up_port = v==0 ? l*2+u%2 : v==1 ? l*16+u/2 : l*4+u%4;
    endfunction

    wire [MMR_POSITIONS-1:0] mmr_back, hda_mmr_back;
    wire [2*ROW_POSITIONS-1:0] hda_row_back, eda_back;
    wire [RACKS*W-1:0] nic;
    wire [4*LEAF_PORTS-1:0] leaf_p;
    wire [2*SPINE_PORTS-1:0] spine_p;
    genvar r, i, k, l, u;
    generate
        if (VARIANT<0 || VARIANT>2) begin : invalid
            rt_error_structured_leaf_spine_variant fail();
        end
    endgenerate

    for (r=0; r<2; r=r+1) begin : rows
        rt_sls_row #(.VARIANT(VARIANT),.RACKS(RACKS_PER_ROW)) row();
    end

    rt_sls_mmr_frame #(.VARIANT(VARIANT),.N(MMR_POSITIONS)) mmr(.front(mmr_front),.back(mmr_back));
    rt_sls_hda_frame #(.VARIANT(VARIANT),.NM(MMR_POSITIONS),.NR(ROW_POSITIONS)) hda(
        .mmr_front(hda_mmr_front),.mmr_back(hda_mmr_back),
        .row_front(hda_row_front),.row_back(hda_row_back));
    for (r=0; r<2; r=r+1) begin : eda
        rt_sls_eda_frame #(.VARIANT(VARIANT),.N(ROW_POSITIONS)) frame(
            .front(eda_front[r*ROW_POSITIONS+:ROW_POSITIONS]),
            .back(eda_back[r*ROW_POSITIONS+:ROW_POSITIONS]));
    end
    // trunk_mpo24(): ceil(fibers/24) MPO24 trunks, position i to position i.
    for (i=0; i<MMR_POSITIONS; i=i+1) begin : mmr_trunks
        rt_sls_cable #(.VARIANT(VARIANT),.ROLE(2)) cable(.a(mmr_back[i]),.b(hda_mmr_back[i]));
    end
    for (r=0; r<2; r=r+1) begin : row_trunks
        for (i=0; i<ROW_POSITIONS; i=i+1) begin : links
            rt_sls_cable #(.VARIANT(VARIANT),.ROLE(3)) cable(
                .a(hda_row_back[r*ROW_POSITIONS+i]),.b(eda_back[r*ROW_POSITIONS+i]));
        end
    end

    for (l=0; l<4; l=l+1) begin : leaves
        rt_sls_switch #(.VARIANT(VARIANT),.SPINE(0),.PORTS(LEAF_PORTS)) leaf(.p(leaf_p[l*LEAF_PORTS+:LEAF_PORTS]));
    end
    for (l=0; l<2; l=l+1) begin : spines
        rt_sls_switch #(.VARIANT(VARIANT),.SPINE(1),.PORTS(SPINE_PORTS)) spine(.p(spine_p[l*SPINE_PORTS+:SPINE_PORTS]));
    end
    for (i=0; i<RACKS; i=i+1) begin : computers
        rt_sls_computer #(.VARIANT(VARIANT),.W(W)) node(.b(nic[i*W+:W]));
        for (k=0; k<W; k=k+1) begin : links
            rt_sls_cable #(.VARIANT(VARIANT),.ROLE(0)) cable(
                .a(leaf_p[down_leaf(VARIANT,i)*LEAF_PORTS+down_port(VARIANT,i,k)]),.b(nic[i*W+k]));
        end
    end
    for (l=0; l<4; l=l+1) begin : uplinks
        for (u=0; u<UPLINKS; u=u+1) begin : links
            rt_sls_cable #(.VARIANT(VARIANT),.ROLE(1)) cable(
                .a(leaf_p[l*LEAF_PORTS+UPLINK_BASE+u]),
                .b(spine_p[up_spine(VARIANT,u)*SPINE_PORTS+up_port(VARIANT,l,u)]));
        end
    end
endmodule
