// Configured 800G lane hardware: one OSFP optic whose eight HDL bits are its
// 100G Tx/Rx lanes. Specification lane groups own the physical faces.
// PRODUCT: 0 = 8x LC duplex, 1 = 2x MPO8, 2 = 1x MPO16, 3 = 2x MPO8 in two leaf rows.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.computer.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.computer.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.computer.v1" : "lane.800g_2xmpo8_two_leaf_rows.computer.v1" *)
module rt_lane800_computer #(parameter PRODUCT=0)(inout wire [7:0] p); endmodule
// Black-box leaf cell. Ports: inout [1:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.leaf.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.leaf.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.leaf.v1" : "lane.800g_2xmpo8_two_leaf_rows.leaf.v1" *)
module rt_lane800_leaf #(parameter PRODUCT=0)(inout wire [1:0] p); endmodule
// Black-box leaf cell. Ports: inout [1:0] p. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.spine.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.spine.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.spine.v1" : "lane.800g_2xmpo8_two_leaf_rows.spine.v1" *)
module rt_lane800_spine #(parameter PRODUCT=0)(inout wire [1:0] p); endmodule
// Black-box leaf cell. Ports: inout a; inout b. Parameters: PRODUCT=0, LENGTH_MM=1000.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.fiber.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.fiber.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.fiber.v1" : "lane.800g_2xmpo8_two_leaf_rows.fiber.v1" *)
module rt_lane800_fiber #(parameter PRODUCT=0,LENGTH_MM=1000)(inout wire a,b); endmodule
// One cable per optic face; MPO assemblies carry LANES lanes end to end.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.fiber.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.patch.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.patch.v1" : "lane.800g_2xmpo8_two_leaf_rows.patch.v1" *)
module rt_lane800_patch #(parameter PRODUCT=0,LANES=1,LENGTH_MM=1000)(inout wire [LANES-1:0] a,b); endmodule
// Eight front lanes in optic faces; eight back LC positions, one lane each.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.compute_panel.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.compute_panel.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.compute_panel.v1" : "lane.800g_2xmpo8_two_leaf_rows.compute_panel.v1" *)
module rt_lane800_compute_panel #(parameter PRODUCT=0)(inout wire [7:0] front,back); endmodule
// Black-box leaf cell. Ports: inout front; inout back. Parameters: PRODUCT=0.
(* blackbox, rt_spec=PRODUCT==0 ? "lane.800g_8xlc.leaf_panel.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.leaf_panel.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.leaf_panel.v1" : "lane.800g_2xmpo8_two_leaf_rows.leaf_panel.v1" *)
module rt_lane800_leaf_panel #(parameter PRODUCT=0)(inout wire front,back); endmodule
// Composition instantiating rt_lane800_compute_panel, rt_lane800_computer,
// rt_lane800_patch. Ports: inout [7:0] p. Parameters: PRODUCT=0. Invalid parameters
// elaborate rt_error_lane800_product_must_be_0_to_3.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.compute_rack.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.compute_rack.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.compute_rack.v1" : "lane.800g_2xmpo8_two_leaf_rows.compute_rack.v1" *)
module rt_lane800_compute_rack #(parameter PRODUCT=0)(inout wire [7:0] p);
    // PRODUCT is a finite selector over the four configured optics. The rt_spec
    // selectors above fall through to product 3 for any other value, so reject
    // unauthored products by name instead of building hardware nobody authored.
    if(PRODUCT<0 || PRODUCT>3) begin:invalid
        rt_error_lane800_product_must_be_0_to_3 fail();
    end
    localparam FACES=PRODUCT==0 ? 8 : PRODUCT==2 ? 1 : 2;
    localparam LANES=8/FACES;
    wire [7:0] lanes,front;
    rt_lane800_computer #(.PRODUCT(PRODUCT)) node0(.p(lanes));
    rt_lane800_compute_panel #(.PRODUCT(PRODUCT)) panel(.front(front),.back(p));
    genvar f;
    for(f=0;f<FACES;f=f+1) begin:patches
        rt_lane800_patch #(.PRODUCT(PRODUCT),.LANES(LANES)) cable(.a(lanes[f*LANES+:LANES]),.b(front[f*LANES+:LANES]));
    end
endmodule
// Composition instantiating rt_lane800_fiber, rt_lane800_leaf, rt_lane800_leaf_panel.
// Ports: inout down; inout up. Parameters: PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.leaf_rack.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.leaf_rack.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.leaf_rack.v1" : "lane.800g_2xmpo8_two_leaf_rows.leaf_rack.v1" *)
module rt_lane800_leaf_rack #(parameter PRODUCT=0)(inout wire down,up);
    wire front;
    wire [1:0] ports;
    rt_lane800_leaf_panel #(.PRODUCT(PRODUCT)) panel(.front(front),.back(down));
    rt_lane800_leaf #(.PRODUCT(PRODUCT)) leaf(.p(ports));
    assign up=ports[1];
    rt_lane800_fiber #(.PRODUCT(PRODUCT)) drop(.a(front),.b(ports[0]));
endmodule
// Composition instantiating rt_lane800_spine. Ports: inout down. Parameters: PRODUCT=0.
(* rt_spec=PRODUCT==0 ? "lane.800g_8xlc.spine_rack.v1" : PRODUCT==1 ? "lane.800g_2xmpo8.spine_rack.v1" : PRODUCT==2 ? "lane.800g_1xmpo16.spine_rack.v1" : "lane.800g_2xmpo8_two_leaf_rows.spine_rack.v1" *)
module rt_lane800_spine_rack #(parameter PRODUCT=0)(inout wire down);
    wire [1:0] ports;
    rt_lane800_spine #(.PRODUCT(PRODUCT)) spine(.p(ports));
    assign down=ports[0];
endmodule
