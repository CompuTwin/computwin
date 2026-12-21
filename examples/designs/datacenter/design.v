// 200MW configured endpoint-rack envelope, two isolated Ethernet planes.
// Parameter changes recompute topology; constraints independently check the cap.
(* rt_spec="datacenter.scope.row.v1" *)
module dc_row #(parameter RACKS=24)(inout wire [383:0] uplinks);
    localparam LEAVES=(RACKS+7)/8;
    wire [RACKS*16-1:0] endpoints;
    wire [2*LEAVES*64-1:0] down;
    genvar r,p,l,c;
    generate
        for(r=0;r<RACKS;r=r+1) begin:computes
            dc_compute_rack unit(.fabric(endpoints[r*16+:16]));
        end
        for(p=0;p<2;p=p+1) begin:planes
            dc_leaf_plane #(.PLANE_ORDINAL(p),.RACKS(RACKS)) plane(
                .down(down[p*LEAVES*64+:LEAVES*64]),
                .up(uplinks[p*3*64+:LEAVES*64]));
            for(c=0;c<RACKS*8;c=c+1) begin:computers
                rt_fiber #(.LENGTH_MM(3000)) trunk(
                    .a(endpoints[c*2+p]),.b(down[(p*LEAVES+c%LEAVES)*64+c/LEAVES]));
            end
        end
    endgenerate
endmodule

(* rt_spec="datacenter.scope.plane.v1" *)
module dc_leaf_plane #(parameter PLANE_ORDINAL=-1,RACKS=24)(
    inout wire [((RACKS+7)/8)*64-1:0] down,up);
    localparam LEAVES=(RACKS+7)/8;
    genvar l;
    generate for(l=0;l<LEAVES;l=l+1) begin:leaves
        dc_leaf_rack #(.CONNECTED((RACKS*8+LEAVES-1-l)/LEAVES)) unit(
            .down(down[l*64+:64]),.up(up[l*64+:64]));
    end endgenerate
endmodule

module dc_compute_fabric #(parameter RACKS=181, ROW_WIDTH=24, LEAVES=23)(inout wire [2*LEAVES*64-1:0] uplinks);
    localparam ROWS=(RACKS+ROW_WIDTH-1)/ROW_WIDTH;
    genvar row_index,p,l;
    generate for(row_index=0;row_index<ROWS;row_index=row_index+1) begin:rows
        localparam ROW_RACKS=(RACKS-row_index*ROW_WIDTH<ROW_WIDTH)?RACKS-row_index*ROW_WIDTH:ROW_WIDTH;
        localparam ROW_LEAVES=(ROW_RACKS+7)/8;
        wire [383:0] row_links;
        dc_row #(.RACKS(ROW_RACKS)) row(.uplinks(row_links));
        for(p=0;p<2;p=p+1) begin:planes
            for(l=0;l<ROW_LEAVES;l=l+1) begin:leaves
                assign uplinks[(p*LEAVES+row_index*((ROW_WIDTH+7)/8)+l)*64+:64]=row_links[(p*3+l)*64+:64];
            end
        end
    end endgenerate
endmodule

(* rt_spec="datacenter.scope.row.v1" *)
module dc_spine_row #(parameter SPINES=23)(inout wire [SPINES*64-1:0] ports);
    genvar s;
    generate for(s=0;s<SPINES;s=s+1) begin:spines dc_spine_rack unit(.p(ports[s*64+:64])); end endgenerate
endmodule

(* rt_spec="datacenter.scope.plane.v1" *)
module dc_spine_plane #(parameter PLANE_ORDINAL=-1,SPINES=23)(inout wire [SPINES*64-1:0] ports);
    dc_spine_row #(.SPINES(SPINES)) spine_row(.ports(ports));
endmodule

module design #(parameter COMPUTE_RACKS = 181);
    dc_datacenter #(.COMPUTE_RACKS(COMPUTE_RACKS)) DC();
endmodule
(* rt_spec="datacenter.scope.datacenter.v1" *)
module dc_datacenter #(parameter COMPUTE_RACKS=181);
    dc_hall #(.COMPUTE_RACKS(COMPUTE_RACKS)) HALL();
endmodule
(* rt_spec="datacenter.scope.hall.v1" *)
module dc_hall #(parameter COMPUTE_RACKS=181);
    `include "exact_packing.vh"
    localparam ROW_WIDTH=rt_exact_row_width(COMPUTE_RACKS,24,8);
    localparam LEAVES=rt_row_owner_count(COMPUTE_RACKS,ROW_WIDTH,8);
    if(ROW_WIDTH<=0) begin: invalid_capacity
        rt_error_population_exceeds_authored_hall_capacity fail();
    end
    wire [2*LEAVES*64-1:0] leaves,spines;
    dc_compute_fabric #(.RACKS(COMPUTE_RACKS),.ROW_WIDTH(ROW_WIDTH),.LEAVES(LEAVES)) compute_budget(.uplinks(leaves));
    genvar p;
    generate for(p=0;p<2;p=p+1) begin:planes
        dc_spine_plane #(.PLANE_ORDINAL(p),.SPINES(LEAVES)) plane(.ports(spines[p*LEAVES*64+:LEAVES*64]));
        rt_rotated_balanced_links #(.OWNERS(LEAVES),.PORTS(64),.LENGTH_MM(6000)) fabric(
            .source_ports(leaves[p*LEAVES*64+:LEAVES*64]),.destination_ports(spines[p*LEAVES*64+:LEAVES*64]));
    end endgenerate
endmodule
