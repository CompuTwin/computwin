// Configured Azure-inspired row/plane composition, generated from rack count.
(* rt_spec="azure_ai.scope.datacenter.v1" *)
module rt_azure_datacenter #(parameter RACKS=72);
    rt_azure_hall #(.RACKS(RACKS)) HALL();
endmodule
// Composition bound to spec `azure_ai.scope.row.v1` instantiating
// rt_azure_compute_rack, rt_azure_fiber, rt_azure_leaf_rack,
// rt_small_dc_decimal_permutation. Ports: inout [255:0] up. Parameters: RACKS=8,
// CAPACITY=8.
(* rt_spec="azure_ai.scope.row.v1" *)
module rt_azure_compute_row #(parameter RACKS=8, CAPACITY=8)(inout wire [255:0] up);
    wire [RACKS*32-1:0] compute_back;
    wire [255:0] leaf_back;
    rt_azure_leaf_rack #(.COMPUTERS(RACKS*8),.PANEL_COMPUTERS(CAPACITY*8)) leaf(.down(leaf_back[CAPACITY*32-1:0]),.up(up));
    genvar r,p,c;
    for(r=0;r<RACKS;r=r+1) begin:racks
        rt_azure_compute_rack #(.ROW_ORDINAL(r)) unit(.fabric(compute_back[r*32+:32]));
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [RACKS*8-1:0] leaf_ordered;
        rt_small_dc_decimal_permutation #(.COUNT(RACKS*8),.FIRST(0),.STEP(1)) leaf_ordering(
            .logical_ports(leaf_ordered),.physical_ports(leaf_back[p*RACKS*8+:RACKS*8]));
        for(r=0;r<RACKS;r=r+1) begin:racks
            wire [7:0] compute_ordered;
            rt_small_dc_decimal_permutation #(.COUNT(8),.FIRST(r*8),.STEP(1)) compute_ordering(
                .logical_ports(compute_ordered),.physical_ports(compute_back[r*32+p*8+:8]));
            for(c=0;c<8;c=c+1) begin:trunks
                rt_azure_fiber #(.LENGTH_MM(2000)) cable(.a(compute_ordered[c]),.b(leaf_ordered[r*8+c]));
            end
        end
    end
endmodule
// Composition bound to spec `azure_ai.scope.row.v1` instantiating rt_azure_spine_rack.
// Ports: inout [639:0] p.
(* rt_spec="azure_ai.scope.row.v1" *)
module rt_azure_spine_row(inout wire [639:0] p); rt_azure_spine_rack rack(.p(p)); endmodule
// Composition bound to spec `azure_ai.scope.plane.v1` instantiating rt_azure_spine_row.
// Ports: inout [639:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="azure_ai.scope.plane.v1" *)
module rt_azure_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [639:0] p); rt_azure_spine_row spine_row(.p(p)); endmodule
// Composition bound to spec `azure_ai.scope.hall.v1` instantiating
// rt_azure_compute_row, rt_azure_fiber, rt_azure_spine_plane, rt_rotating_tier_ports.
// Ports: none. Parameters: RACKS=72. Invalid parameters elaborate
// rt_error_rt_azure_population_must_fit_authored_hall.
(* rt_spec="azure_ai.scope.hall.v1" *)
module rt_azure_hall #(parameter RACKS=72);
    `include "exact_packing.vh"
    localparam WIDTH=rt_exact_row_width(RACKS,8,9);
    localparam ROWS=(RACKS+WIDTH-1)/WIDTH;
    localparam UPLINKS=WIDTH*8;
    if(RACKS<1 || RACKS>72 || WIDTH<1) begin:invalid_population
        rt_error_rt_azure_population_must_fit_authored_hall fail();
    end
    wire [ROWS*256-1:0] up;
    genvar r,p,l,k;
    for(r=0;r<ROWS;r=r+1) begin:rows
        localparam COUNT=(RACKS-r*WIDTH<WIDTH)?RACKS-r*WIDTH:WIDTH;
        rt_azure_compute_row #(.RACKS(COUNT),.CAPACITY(WIDTH)) row(.up(up[r*256+:256]));
    end
    for(p=0;p<4;p=p+1) begin:planes
        wire [639:0] spine_ports;
        wire [ROWS*UPLINKS-1:0] targets;
        rt_azure_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spine_ports));
        rt_rotating_tier_ports #(.SOURCES(ROWS),.DESTINATIONS(5),.LINKS_PER_SOURCE(UPLINKS),.PORTS_PER_DESTINATION(128)) distribution(
            .source_side(targets),.destination_side(spine_ports));
        for(l=0;l<ROWS;l=l+1) begin:leaves
            for(k=0;k<UPLINKS;k=k+1) begin:uplinks
                rt_azure_fiber #(.LENGTH_MM(30000)) cable(.a(up[l*256+p*64+k]),.b(targets[l*UPLINKS+k]));
            end
        end
    end
endmodule
