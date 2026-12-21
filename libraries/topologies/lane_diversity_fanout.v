// Independent single-NIC planes: NIC n of every computer joins plane n. Each row
// has four 16-computer racks and two leaves per plane; SPINES spines per plane
// stripe all row leaves round-robin. PRODUCT selects the configured hardware
// (0 or 1); any other value elaborates rt_error_fanout_product_must_be_0_or_1.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.datacenter.v1" : "lane.fanout.datacenter.v1" *)
module rt_fanout_datacenter #(parameter PRODUCT=0,NICS=16,ROWS=1,SPINES=1,UPLINK_MM=12000);
    generate
        if (PRODUCT != 0 && PRODUCT != 1) begin: invalid
            rt_error_fanout_product_must_be_0_or_1 fail();
        end
    endgenerate
    rt_fanout_hall #(.PRODUCT(PRODUCT),.NICS(NICS),.ROWS(ROWS),.SPINES(SPINES),.UPLINK_MM(UPLINK_MM)) HALL();
endmodule
// Composition instantiating rt_fanout_leaf_rack. Ports: inout [63:0] down; inout up.
// Parameters: PLANE_ORDINAL=-1, PRODUCT=0.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.plane.v1" : "lane.fanout.plane.v1" *)
module rt_fanout_leaf_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0)(inout wire [63:0] down,up);
    genvar l;
    for(l=0;l<2;l=l+1) begin:leaves
        rt_fanout_leaf_rack #(.PRODUCT(PRODUCT),.ORDINAL(l),.LEAVES(2)) rack(.down(down[l*32+:32]),.up(up[l*32+:32]));
    end
endmodule
// Composition instantiating rt_fanout_compute_rack, rt_fanout_fiber,
// rt_fanout_leaf_plane, rt_fanout_nic_major_order, rt_small_dc_decimal_permutation.
// Ports: inout [NICS*64-1:0] up. Parameters: PRODUCT=0, NICS=16.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.row.v1" : "lane.fanout.row.v1" *)
module rt_fanout_row #(parameter PRODUCT=0,NICS=16)(inout wire [NICS*64-1:0] up);
    wire [NICS*64-1:0] compute_back,compute_ordered;
    wire [NICS*64-1:0] leaf_back,leaf_ordered;
    genvar r,p,l,c,n;
    for(r=0;r<4;r=r+1) begin:racks
        rt_fanout_compute_rack #(.PRODUCT(PRODUCT),.NICS(NICS),.ORDINAL(r)) rack(.p(compute_back[r*NICS*16+:NICS*16]));
        rt_fanout_nic_major_order #(.ORDINAL(r),.NICS(NICS)) source_order(
            .logical_ports(compute_ordered[r*NICS*16+:NICS*16]),.physical_ports(compute_back[r*NICS*16+:NICS*16]));
    end
    for(p=0;p<NICS;p=p+1) begin:planes
        rt_fanout_leaf_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT)) plane(.down(leaf_back[p*64+:64]),.up(up[p*64+:64]));
        for(l=0;l<2;l=l+1) begin:destination_order
            rt_small_dc_decimal_permutation #(.COUNT(32),.FIRST(l),.STEP(2)) order(
                .logical_ports(leaf_ordered[p*64+l*32+:32]),.physical_ports(leaf_back[p*64+l*32+:32]));
        end
    end
    // Row-local endpoint e alternates leaves; NIC n selects the plane.
    for(r=0;r<4;r=r+1) begin:trunk_racks
        for(c=0;c<16;c=c+1) begin:computers
            localparam ENDPOINT=r*16+c;
            for(n=0;n<NICS;n=n+1) begin:trunks
                rt_fanout_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(4000)) cable(.a(compute_ordered[r*NICS*16+n*16+c]),
                    .b(leaf_ordered[n*64+(ENDPOINT%2)*32+ENDPOINT/2]));
            end
        end
    end
endmodule
// Composition instantiating rt_fanout_spine_rack. Ports: inout [SPINES*64-1:0] p.
// Parameters: PRODUCT=0, SPINES=1.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.row.v1" : "lane.fanout.row.v1" *)
module rt_fanout_spine_row #(parameter PRODUCT=0,SPINES=1)(inout wire [SPINES*64-1:0] p);
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:racks
        rt_fanout_spine_rack #(.PRODUCT(PRODUCT)) rack(.p(p[s*64+:64]));
    end
endmodule
// Composition instantiating rt_fanout_fiber, rt_fanout_spine_row,
// rt_rotating_tier_ports. Ports: inout [ROWS*64-1:0] down. Parameters:
// PLANE_ORDINAL=-1, PRODUCT=0, ROWS=1, SPINES=1, UPLINK_MM=12000.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.plane.v1" : "lane.fanout.plane.v1" *)
module rt_fanout_spine_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0,ROWS=1,SPINES=1,UPLINK_MM=12000)(inout wire [ROWS*64-1:0] down);
    wire [ROWS*64-1:0] targets;
    wire [SPINES*64-1:0] ports;
    rt_fanout_spine_row #(.PRODUCT(PRODUCT),.SPINES(SPINES)) spine_row(.p(ports));
    rt_rotating_tier_ports #(.SOURCES(ROWS*2),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(32),.PORTS_PER_DESTINATION(64)) distribution(
        .source_side(targets),.destination_side(ports));
    genvar k;
    for(k=0;k<ROWS*64;k=k+1) begin:uplinks
        rt_fanout_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(UPLINK_MM)) cable(.a(down[k]),.b(targets[k]));
    end
endmodule
// Composition instantiating rt_fanout_row, rt_fanout_spine_plane. Ports: none.
// Parameters: PRODUCT=0, NICS=16, ROWS=1, SPINES=1, UPLINK_MM=12000.
(* rt_spec=PRODUCT==1 ? "lane.cross_row.hall.v1" : "lane.fanout.hall.v1" *)
module rt_fanout_hall #(parameter PRODUCT=0,NICS=16,ROWS=1,SPINES=1,UPLINK_MM=12000);
    wire [ROWS*NICS*64-1:0] up;
    genvar r,p;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_fanout_row #(.PRODUCT(PRODUCT),.NICS(NICS)) row(.up(up[r*NICS*64+:NICS*64]));
    end
    for(p=0;p<NICS;p=p+1) begin:planes
        wire [ROWS*64-1:0] down;
        for(r=0;r<ROWS;r=r+1) begin:row_leaves
            assign down[r*64+:64]=up[r*NICS*64+p*64+:64];
        end
        rt_fanout_spine_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT),.ROWS(ROWS),.SPINES(SPINES),.UPLINK_MM(UPLINK_MM)) plane(.down(down));
    end
endmodule
