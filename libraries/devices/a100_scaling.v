// Configured A100 nonblocking source assemblies. Device facts remain in bindings.
(* blackbox, rt_spec="configured.a100.scaling_panel.v1" *)
module rt_a100_scaling_panel #(parameter POSITIONS=32)(inout wire [POSITIONS-1:0] front,back); endmodule
// Composition bound to spec `configured.a100.compute_rack.v1` instantiating
// rt_a100_computer, rt_a100_incidence, rt_a100_nvswitch, rt_a100_panel32,
// rt_full_bipartite_ports, rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [31:0] fabric. Parameters: GLOBAL_RACK=0, LEAF_RACKS=1.
(* rt_spec="configured.a100.compute_rack.v1" *)
module rt_a100_scaling_compute_rack #(parameter GLOBAL_RACK=0,LEAF_RACKS=1)(inout wire [31:0] fabric);
 wire [31:0] nics,front;
 wire [255:0] gpu_links,linked,tray_ports;
 rt_a100_panel32 panel(.front(front),.back(fabric));
 rt_full_bipartite_ports #(.LEFT(32),.RIGHT(8)) pairing(.left(linked),.right(tray_ports));
 genvar c,s,i,p,l;
 for(c=0;c<4;c=c+1) begin:computers rt_a100_computer unit(.uplink(nics[c*8+:8]),.nvlink(gpu_links[c*64+:64])); end
 for(s=0;s<8;s=s+1) begin:trays rt_a100_nvswitch unit(.p(tray_ports[s*32+:32])); end
 for(i=0;i<256;i=i+1) begin:incidences rt_a100_incidence link(.a(gpu_links[i]),.b(linked[i])); end
 for(p=0;p<8;p=p+1) begin:planes
  wire [3:0] ordered;
  // The source allocates each plane's four faces by global computer ordinal,
  // independently of the round-robin destination leaf.
  rt_small_dc_decimal_permutation #(.COUNT(4),.FIRST(GLOBAL_RACK*4)) order(.logical_ports(ordered),.physical_ports(front[p*4+:4]));
  for(c=0;c<4;c=c+1) begin:patches rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(nics[c*8+p]),.b(ordered[c])); end
 end
endmodule
// Composition bound to spec `configured.a100.row.v1` instantiating
// rt_a100_scaling_compute_rack. Ports: inout [RACKS_PER_ROW*32-1:0] fabric. Parameters:
// ROW=0, RACKS_PER_ROW=4, LEAF_RACKS=1.
(* rt_spec="configured.a100.row.v1" *)
module rt_a100_scaling_compute_row #(parameter ROW=0,RACKS_PER_ROW=4,LEAF_RACKS=1)(inout wire [RACKS_PER_ROW*32-1:0] fabric);
 genvar r;
 for(r=0;r<RACKS_PER_ROW;r=r+1) begin:racks rt_a100_scaling_compute_rack #(.GLOBAL_RACK(ROW*RACKS_PER_ROW+r),.LEAF_RACKS(LEAF_RACKS)) rack(.fabric(fabric[r*32+:32])); end
endmodule
// Composition bound to spec `configured.a100.scaling_leaf_rack.v1` instantiating
// rt_a100_leaf, rt_a100_scaling_panel, rt_small_dc_decimal_permutation,
// rt_small_dc_fiber. Ports: inout [ACTIVE-1:0] down; inout up. Parameters: ACTIVE=32,
// LEAF=0, LEAF_RACKS=1.
(* rt_spec="configured.a100.scaling_leaf_rack.v1" *)
module rt_a100_scaling_leaf_rack #(parameter ACTIVE=32,LEAF=0,LEAF_RACKS=1)(inout wire [ACTIVE-1:0] down,up);
 wire [ACTIVE-1:0] front,ordered;
 wire [63:0] p;
 rt_a100_scaling_panel #(.POSITIONS(ACTIVE)) panel(.front(front),.back(down));
 rt_a100_leaf leaf(.p(p));
 assign up=p[32+:ACTIVE];
 rt_small_dc_decimal_permutation #(.FIRST(LEAF),.STEP(LEAF_RACKS),.COUNT(ACTIVE)) order(.logical_ports(ordered),.physical_ports(front));
 genvar c;
 for(c=0;c<ACTIVE;c=c+1) begin:patches rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(p[c]),.b(ordered[c])); end
endmodule
// Composition bound to spec `configured.a100.plane.v1` instantiating
// rt_a100_scaling_leaf_rack. Ports: inout [LEAF_RACKS*ACTIVE-1:0] down; inout up.
// Parameters: PLANE_ORDINAL=-1, LEAF_RACKS=1, ACTIVE=32.
(* rt_spec="configured.a100.plane.v1" *)
module rt_a100_scaling_leaf_plane #(parameter PLANE_ORDINAL=-1,LEAF_RACKS=1,ACTIVE=32)(inout wire [LEAF_RACKS*ACTIVE-1:0] down,up);
 genvar l;
 for(l=0;l<LEAF_RACKS;l=l+1) begin:racks rt_a100_scaling_leaf_rack #(.ACTIVE(ACTIVE),.LEAF(l),.LEAF_RACKS(LEAF_RACKS)) rack(.down(down[l*ACTIVE+:ACTIVE]),.up(up[l*ACTIVE+:ACTIVE])); end
endmodule
// Composition bound to spec `configured.a100.row.v1` instantiating
// rt_a100_scaling_leaf_plane. Ports: inout [8*LEAF_RACKS*ACTIVE-1:0] down; inout up.
// Parameters: LEAF_RACKS=1, ACTIVE=32.
(* rt_spec="configured.a100.row.v1" *)
module rt_a100_scaling_leaf_row #(parameter LEAF_RACKS=1,ACTIVE=32)(inout wire [8*LEAF_RACKS*ACTIVE-1:0] down,up);
 genvar p;
 for(p=0;p<8;p=p+1) begin:planes rt_a100_scaling_leaf_plane #(.PLANE_ORDINAL(p),.LEAF_RACKS(LEAF_RACKS),.ACTIVE(ACTIVE)) plane(.down(down[p*LEAF_RACKS*ACTIVE+:LEAF_RACKS*ACTIVE]),.up(up[p*LEAF_RACKS*ACTIVE+:LEAF_RACKS*ACTIVE])); end
endmodule
// Composition instantiating rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [RACKS*32-1:0] computers; inout leaves. Parameters: RACKS=8, LEAF_RACKS=1,
// TRUNK_MM=16000.
module rt_a100_scaling_trunks #(parameter RACKS=8,LEAF_RACKS=1,TRUNK_MM=16000)(inout wire [RACKS*32-1:0] computers,leaves);
 localparam COMPUTERS=RACKS*4,ACTIVE=COMPUTERS/LEAF_RACKS;
 wire [RACKS*32-1:0] ordered_computers,ordered_leaves;
 genvar r,p,c,l;
 for(r=0;r<RACKS;r=r+1) begin:racks
  for(p=0;p<8;p=p+1) begin:planes
   rt_small_dc_decimal_permutation #(.FIRST(r*4),.COUNT(4)) order(.logical_ports(ordered_computers[r*32+p*4+:4]),.physical_ports(computers[r*32+p*4+:4]));
  end
 end
 for(p=0;p<8;p=p+1) begin:planes
  for(l=0;l<LEAF_RACKS;l=l+1) begin:leaf_orders
   rt_small_dc_decimal_permutation #(.FIRST(l),.STEP(LEAF_RACKS),.COUNT(ACTIVE)) order(.logical_ports(ordered_leaves[p*COMPUTERS+l*ACTIVE+:ACTIVE]),.physical_ports(leaves[p*COMPUTERS+l*ACTIVE+:ACTIVE]));
  end
  for(c=0;c<COMPUTERS;c=c+1) begin:computers
   rt_small_dc_fiber #(.LENGTH_MM(TRUNK_MM)) cable(.a(ordered_computers[(c/4)*32+p*4+c%4]),.b(ordered_leaves[p*COMPUTERS+(c%LEAF_RACKS)*ACTIVE+c/LEAF_RACKS]));
  end
 end
endmodule
// Composition bound to spec `configured.a100.hall.v1` instantiating
// rt_a100_scaling_compute_row, rt_a100_scaling_leaf_row, rt_a100_scaling_trunks,
// rt_a100_spine_plane, rt_small_dc_fiber. Ports: none. Parameters: RACKS=8,
// RACKS_PER_ROW=4, LEAF_RACKS=1, TRUNK_MM=16000. Rows are whole (RACKS divides by
// RACKS_PER_ROW), each leaf takes an equal share of the RACKS*4 computers on at most
// its 32 uplink ports (32..63), and one plane's leaves use at most the 64 spine ports.
// Any other population elaborates rt_error_a100_scaling_population_outside_hall.
(* rt_spec="configured.a100.hall.v1" *)
module rt_a100_scaling_hall #(parameter RACKS=8,RACKS_PER_ROW=4,LEAF_RACKS=1,TRUNK_MM=16000);
 localparam COMPUTERS=RACKS*4,ACTIVE=COMPUTERS/LEAF_RACKS;
 wire [COMPUTERS*8-1:0] computers,down,up;
 wire [511:0] spines;
 genvar r,p,l,u;
 if (RACKS<1 || RACKS_PER_ROW<1 || LEAF_RACKS<1 || RACKS%RACKS_PER_ROW!=0
  || (RACKS*4)%LEAF_RACKS!=0 || RACKS*4/LEAF_RACKS>32 || RACKS*4>64)
  begin: invalid rt_error_a100_scaling_population_outside_hall fail(); end
 for(r=0;r<RACKS/RACKS_PER_ROW;r=r+1) begin:rows rt_a100_scaling_compute_row #(.ROW(r),.RACKS_PER_ROW(RACKS_PER_ROW),.LEAF_RACKS(LEAF_RACKS)) row(.fabric(computers[r*RACKS_PER_ROW*32+:RACKS_PER_ROW*32])); end
 rt_a100_scaling_leaf_row #(.LEAF_RACKS(LEAF_RACKS),.ACTIVE(ACTIVE)) leaf_row(.down(down),.up(up));
 rt_a100_scaling_trunks #(.RACKS(RACKS),.LEAF_RACKS(LEAF_RACKS),.TRUNK_MM(TRUNK_MM)) trunks(.computers(computers),.leaves(down));
 for(p=0;p<8;p=p+1) begin:planes
  rt_a100_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*64+:64]));
  for(l=0;l<LEAF_RACKS;l=l+1) begin:leaves
   for(u=0;u<ACTIVE;u=u+1) begin:uplinks rt_small_dc_fiber #(.LENGTH_MM(24000)) cable(.a(up[p*COMPUTERS+l*ACTIVE+u]),.b(spines[p*64+l*ACTIVE+u])); end
  end
 end
endmodule
// Composition bound to spec `configured.a100.datacenter.v1` instantiating
// rt_a100_scaling_hall. Ports: none. Parameters: RACKS=8, RACKS_PER_ROW=4,
// LEAF_RACKS=1, TRUNK_MM=16000.
(* rt_spec="configured.a100.datacenter.v1" *)
module rt_a100_scaling_datacenter #(parameter RACKS=8,RACKS_PER_ROW=4,LEAF_RACKS=1,TRUNK_MM=16000);
 rt_a100_scaling_hall #(.RACKS(RACKS),.RACKS_PER_ROW(RACKS_PER_ROW),.LEAF_RACKS(LEAF_RACKS),.TRUNK_MM(TRUNK_MM)) HALL();
endmodule
