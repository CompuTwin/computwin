// Full lane isolation: lane n of the single 800G optic joins plane n through its
// own leaf rack in a dedicated leaf row; each plane has one spine.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.datacenter.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.datacenter.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.datacenter.v1" : "lane.800g_2xmpo8_two_leaf_rows.datacenter.v1" *)
module rt_lane800_datacenter #(parameter PRODUCT=0);
    rt_lane800_hall #(.PRODUCT(PRODUCT)) HALL();
endmodule
// Planes 0-3 and 4-7 occupy two dedicated leaf rows.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.datacenter.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.datacenter.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.datacenter.v1" : "lane.800g_2xmpo8_two_leaf_rows.datacenter.v1" *)
module rt_lane800_split_datacenter #(parameter PRODUCT=3);
    rt_lane800_split_hall #(.PRODUCT(PRODUCT)) HALL();
endmodule
// Composition instantiating rt_lane800_compute_rack. Ports: inout [7:0] up. Parameters:
// PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.row.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.row.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.row.v1" : "lane.800g_2xmpo8_two_leaf_rows.row.v1" *)
module rt_lane800_row #(parameter PRODUCT=0)(inout wire [7:0] up);
    genvar r;
    for(r=0;r<1;r=r+1) begin:racks
        rt_lane800_compute_rack #(.PRODUCT(PRODUCT)) rack(.p(up));
    end
endmodule
// Composition instantiating rt_lane800_leaf_rack. Ports: inout down; inout up.
// Parameters: PLANE_ORDINAL=-1, PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.plane.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.plane.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.plane.v1" : "lane.800g_2xmpo8_two_leaf_rows.plane.v1" *)
module rt_lane800_leaf_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0)(inout wire down,up);
    genvar l;
    for(l=0;l<1;l=l+1) begin:leaves
        rt_lane800_leaf_rack #(.PRODUCT(PRODUCT)) rack(.down(down),.up(up));
    end
endmodule
// Plane generate indices are global, so plane p keeps its identity in any row.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.row.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.row.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.row.v1" : "lane.800g_2xmpo8_two_leaf_rows.row.v1" *)
module rt_lane800_leaf_row #(parameter PRODUCT=0,FIRST=0,COUNT=8)(inout wire [COUNT-1:0] down,up);
    genvar p;
    for(p=FIRST;p<FIRST+COUNT;p=p+1) begin:planes
        rt_lane800_leaf_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT)) plane(.down(down[p-FIRST]),.up(up[p-FIRST]));
    end
endmodule
// Composition instantiating rt_lane800_spine_rack. Ports: inout down. Parameters:
// PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.row.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.row.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.row.v1" : "lane.800g_2xmpo8_two_leaf_rows.row.v1" *)
module rt_lane800_spine_row #(parameter PRODUCT=0)(inout wire down);
    genvar s;
    for(s=0;s<1;s=s+1) begin:racks
        rt_lane800_spine_rack #(.PRODUCT(PRODUCT)) rack(.down(down));
    end
endmodule
// Composition instantiating rt_lane800_spine_row. Ports: inout down. Parameters:
// PLANE_ORDINAL=-1, PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.plane.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.plane.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.plane.v1" : "lane.800g_2xmpo8_two_leaf_rows.plane.v1" *)
module rt_lane800_spine_plane #(parameter PLANE_ORDINAL=-1,PRODUCT=0)(inout wire down);
    rt_lane800_spine_row #(.PRODUCT(PRODUCT)) spine_row(.down(down));
endmodule
// Lane trunks run 3 m to each plane's leaf panel; leaf uplinks run 6 m to the plane spine.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.hall.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.hall.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.hall.v1" : "lane.800g_2xmpo8_two_leaf_rows.hall.v1" *)
module rt_lane800_hall #(parameter PRODUCT=0);
    wire [7:0] compute,leaf_down,leaf_up,spine_down;
    genvar r,p;
    for(r=0;r<1;r=r+1) begin:rows
        rt_lane800_row #(.PRODUCT(PRODUCT)) row(.up(compute));
    end
    rt_lane800_leaf_row #(.PRODUCT(PRODUCT),.FIRST(0),.COUNT(8)) LEAF_ROW(.down(leaf_down[7:0]),.up(leaf_up[7:0]));
    for(p=0;p<8;p=p+1) begin:planes
        rt_lane800_spine_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT)) plane(.down(spine_down[p]));
        rt_lane800_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(3000)) trunk(.a(compute[p]),.b(leaf_down[p]));
        rt_lane800_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(6000)) uplink(.a(leaf_up[p]),.b(spine_down[p]));
    end
endmodule
// Lane trunks run 3 m to each plane's leaf panel; leaf uplinks run 6 m to the plane spine.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.hall.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.hall.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.hall.v1" : "lane.800g_2xmpo8_two_leaf_rows.hall.v1" *)
module rt_lane800_split_hall #(parameter PRODUCT=0);
    wire [7:0] compute,leaf_down,leaf_up,spine_down;
    genvar r,p;
    for(r=0;r<1;r=r+1) begin:rows
        rt_lane800_row #(.PRODUCT(PRODUCT)) row(.up(compute));
    end
    rt_lane800_leaf_row #(.PRODUCT(PRODUCT),.FIRST(0),.COUNT(4)) LEAF_ROW_0(.down(leaf_down[3:0]),.up(leaf_up[3:0]));
    rt_lane800_leaf_row #(.PRODUCT(PRODUCT),.FIRST(4),.COUNT(4)) LEAF_ROW_1(.down(leaf_down[7:4]),.up(leaf_up[7:4]));
    for(p=0;p<8;p=p+1) begin:planes
        rt_lane800_spine_plane #(.PLANE_ORDINAL(p),.PRODUCT(PRODUCT)) plane(.down(spine_down[p]));
        rt_lane800_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(3000)) trunk(.a(compute[p]),.b(leaf_down[p]));
        rt_lane800_fiber #(.PRODUCT(PRODUCT),.LENGTH_MM(6000)) uplink(.a(leaf_up[p]),.b(spine_down[p]));
    end
endmodule
