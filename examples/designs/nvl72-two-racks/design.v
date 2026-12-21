// Configured 2-compute-rack GB200 fabric, with explicit separate support racks.
(* blackbox, rt_spec="configured.nvl72.panel72.v1" *)
module nvl_panel(inout wire [71:0] front,back); endmodule
module design; nvl_dc DC(); endmodule
(* rt_spec="configured.nvl72.scope.datacenter.v1" *)
module nvl_dc; nvl_hall HALL(); endmodule
(* rt_spec="configured.nvl72.scope.hall.v1" *)
module nvl_hall;
    wire [287:0] leaf_trunks,spine_trunks;
    nvl_row ROW_0(.trunks(leaf_trunks));
    nvl_spine_plane #(.PLANE_ORDINAL(0),.UPLINKS(12)) PLANE_0(.trunks(spine_trunks[0 +:72]));
    nvl_spine_plane #(.PLANE_ORDINAL(1),.UPLINKS(12)) PLANE_1(.trunks(spine_trunks[72 +:72]));
    nvl_spine_plane #(.PLANE_ORDINAL(2),.UPLINKS(12)) PLANE_2(.trunks(spine_trunks[144 +:72]));
    nvl_spine_plane #(.PLANE_ORDINAL(3),.UPLINKS(12)) PLANE_3(.trunks(spine_trunks[216 +:72]));
    genvar plane,position;
    generate for(plane=0;plane<4;plane=plane+1) begin:planes
        for(position=0;position<72;position=position+1) begin:positions
            nvl_trunk trunk(.a(leaf_trunks[plane*72+position]),.b(spine_trunks[plane*72+position]));
        end
    end endgenerate
endmodule
(* rt_spec="configured.nvl72.scope.row.v1" *)
module nvl_row(inout wire [287:0] trunks);
    wire [287:0] ethernet;
    wire [3071:0] leaf_ports;
    nvl_compute_rack RACK_0(.ethernet(ethernet[0 +:144]));
    nvl_compute_rack RACK_1(.ethernet(ethernet[144 +:144]));
    nvl_leaf_plane #(.PLANE_ORDINAL(0),.UPLINKS(12)) LEAF_PLANE_0(.ports(leaf_ports[0 +:768]),.trunks(trunks[0 +:72]));
    nvl_leaf_plane #(.PLANE_ORDINAL(1),.UPLINKS(12)) LEAF_PLANE_1(.ports(leaf_ports[768 +:768]),.trunks(trunks[72 +:72]));
    nvl_leaf_plane #(.PLANE_ORDINAL(2),.UPLINKS(12)) LEAF_PLANE_2(.ports(leaf_ports[1536 +:768]),.trunks(trunks[144 +:72]));
    nvl_leaf_plane #(.PLANE_ORDINAL(3),.UPLINKS(12)) LEAF_PLANE_3(.ports(leaf_ports[2304 +:768]),.trunks(trunks[216 +:72]));
    genvar tray,plane,face;
    generate for(tray=0;tray<36;tray=tray+1) begin:trays
        for(plane=0;plane<4;plane=plane+1) begin:planes
            for(face=0;face<2;face=face+1) begin:faces
                nvl_direct cable(.a(ethernet[tray*8+plane*2+face]),
                    .b(leaf_ports[plane*768+((2*tray+face)%6)*128+(2*tray+face)/6]));
            end
        end
    end endgenerate
endmodule
