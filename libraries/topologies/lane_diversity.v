// Reusable whole-trunk CLOS: 16 computers/rack, explicit leaf and spine hardware.
(* rt_spec="lane.single.datacenter.v1" *)
module rt_single_trunk_datacenter #(parameter RACKS=4);
    rt_single_trunk_hall #(.RACKS(RACKS)) HALL();
endmodule
// One row of RACKS compute racks and RACKS leaf racks. Compute endpoint
// e = rack*16+computer is cabled to leaf e%RACKS, port e/RACKS, through
// decimal-order permutations; `up` carries each leaf rack's 16 uplinks.
(* rt_spec="lane.single.row.v1" *)
module rt_single_trunk_row #(parameter RACKS=4)(inout wire [RACKS*16-1:0] up);
    wire [RACKS*16-1:0] compute_back,leaf_back,leaf_ordered;
    genvar r,l,c;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_single_trunk_compute_rack #(.ORDINAL(r)) rack(.p(compute_back[r*16+:16]));
    end
    for(l=0;l<RACKS;l=l+1) begin:leaves
        rt_single_trunk_leaf_rack #(.ORDINAL(l),.LEAVES(RACKS)) rack(
            .down(leaf_back[l*16+:16]),.up(up[l*16+:16]));
        rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(l),.STEP(RACKS)) destination_order(
            .logical_ports(leaf_ordered[l*16+:16]),.physical_ports(leaf_back[l*16+:16]));
    end
    for(r=0;r<RACKS;r=r+1) begin:trunk_racks
        wire [15:0] compute_ordered;
        rt_small_dc_decimal_permutation #(.COUNT(16),.FIRST(r*16),.STEP(1)) source_order(
            .logical_ports(compute_ordered),.physical_ports(compute_back[r*16+:16]));
        for(c=0;c<16;c=c+1) begin:trunks
            localparam ENDPOINT=r*16+c;
            localparam LEAF=ENDPOINT%RACKS;
            localparam PORT=ENDPOINT/RACKS;
            rt_single_trunk_fiber #(.LENGTH_MM(4000)) cable(.a(compute_ordered[c]),.b(leaf_ordered[LEAF*16+PORT]));
        end
    end
endmodule
// SPINES spine racks; rack s exposes its 32 ports as p[s*32+:32].
(* rt_spec="lane.single.row.v1" *)
module rt_single_trunk_spine_row #(parameter SPINES=2)(inout wire [SPINES*32-1:0] p);
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:racks
        rt_single_trunk_spine_rack rack(.p(p[s*32+:32]));
    end
endmodule
// One row of RACKS racks plus (RACKS+1)/2 spine racks. Leaf uplinks are striped
// onto spine ports by rt_rotating_tier_ports; RACKS outside 1..4 elaborates
// rt_error_single_trunk_racks_must_fit_original_row.
(* rt_spec="lane.single.hall.v1" *)
module rt_single_trunk_hall #(parameter RACKS=4);
    localparam SPINES=(RACKS+1)/2;
    genvar r,k;
    if(RACKS<1 || RACKS>4) begin:invalid
        rt_error_single_trunk_racks_must_fit_original_row fail();
    end
    wire [RACKS*16-1:0] up,targets;
    wire [SPINES*32-1:0] spine_ports;
    rt_single_trunk_spine_row #(.SPINES(SPINES)) spine_row(.p(spine_ports));
    for(r=0;r<1;r=r+1) begin:rows
        rt_single_trunk_row #(.RACKS(RACKS)) row(.up(up));
    end
    rt_rotating_tier_ports #(.SOURCES(RACKS),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(16),.PORTS_PER_DESTINATION(32)) distribution(
        .source_side(targets),.destination_side(spine_ports));
    for(k=0;k<RACKS*16;k=k+1) begin:uplinks
        rt_single_trunk_fiber #(.LENGTH_MM(12000)) cable(.a(up[k]),.b(targets[k]));
    end
endmodule
