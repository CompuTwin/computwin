// Complete ten-rack configured source. No runtime YAML or generated endpoint list.
(* blackbox, rt_spec="configured.a100.gpu.v1" *) module rt_a100_gpu(inout wire [7:0] nvlink); endmodule
(* blackbox, rt_spec="configured.a100.nvswitch.v1" *) module rt_a100_nvswitch(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="configured.a100.incidence.v1" *) module rt_a100_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.a100.leaf.v1" *) module rt_a100_leaf(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="configured.a100.spine.v1" *) module rt_a100_spine(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="configured.a100.panel32.v1" *) module rt_a100_panel32(inout wire [31:0] front,back); endmodule
(* blackbox, rt_spec="configured.a100.panel40.v1" *) module rt_a100_panel40(inout wire [39:0] front,back); endmodule
(* rt_spec="configured.a100.computer.v1" *)
module rt_a100_computer(inout wire [7:0] uplink,inout wire [63:0] nvlink);
 genvar g;
 for(g=0;g<8;g=g+1) begin:gpus rt_a100_gpu chip(.nvlink(nvlink[g*8+:8])); end
endmodule
// Composition bound to spec `configured.a100.compute_rack.v1` instantiating
// rt_a100_computer, rt_a100_incidence, rt_a100_nvswitch, rt_a100_panel32,
// rt_full_bipartite_ports, rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [31:0] fabric. Parameters: GLOBAL_RACK=0.
(* rt_spec="configured.a100.compute_rack.v1" *)
module rt_a100_compute_rack #(parameter GLOBAL_RACK=0)(inout wire [31:0] fabric);
 wire [31:0] nics,front;
 wire [255:0] gpu_links,linked,tray_ports;
 rt_a100_panel32 panel(.front(front),.back(fabric));
 rt_full_bipartite_ports #(.LEFT(32),.RIGHT(8)) pairing(.left(linked),.right(tray_ports));
 genvar c,s,i,p;
 for(c=0;c<4;c=c+1) begin:computers rt_a100_computer unit(.uplink(nics[c*8+:8]),.nvlink(gpu_links[c*64+:64])); end
 for(s=0;s<8;s=s+1) begin:trays rt_a100_nvswitch unit(.p(tray_ports[s*32+:32])); end
 for(i=0;i<256;i=i+1) begin:incidences rt_a100_incidence link(.a(gpu_links[i]),.b(linked[i])); end
 for(p=0;p<8;p=p+1) begin:planes
  wire [3:0] ordered;
  rt_small_dc_decimal_permutation #(.COUNT(4),.FIRST(GLOBAL_RACK*4)) order(.logical_ports(ordered),.physical_ports(front[p*4+:4]));
  for(c=0;c<4;c=c+1) begin:patches rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(nics[c*8+p]),.b(ordered[c])); end
 end
endmodule
// Composition bound to spec `configured.a100.row.v1` instantiating
// rt_a100_compute_rack. Ports: inout [159:0] fabric. Parameters: ROW=0.
(* rt_spec="configured.a100.row.v1" *)
module rt_a100_compute_row #(parameter ROW=0)(inout wire [159:0] fabric);
 genvar r;
 for(r=0;r<5;r=r+1) begin:racks rt_a100_compute_rack #(.GLOBAL_RACK(ROW*5+r)) rack(.fabric(fabric[r*32+:32])); end
endmodule
// Composition bound to spec `configured.a100.leaf_rack.v1` instantiating rt_a100_leaf,
// rt_a100_panel40, rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [39:0] down; inout [20:0] up.
(* rt_spec="configured.a100.leaf_rack.v1" *)
module rt_a100_leaf_rack(inout wire [39:0] down,inout wire [20:0] up);
 wire [39:0] front,ordered;
 wire [63:0] p;
 rt_a100_panel40 panel(.front(front),.back(down));
 rt_a100_leaf leaf(.p(p));
 assign up=p[42+:21];
 rt_small_dc_decimal_permutation #(.COUNT(40)) order(.logical_ports(ordered),.physical_ports(front));
 genvar c;
 for(c=0;c<40;c=c+1) begin:patches rt_small_dc_fiber #(.LENGTH_MM(1000)) cable(.a(p[c]),.b(ordered[c])); end
endmodule
// Composition bound to spec `configured.a100.plane.v1` instantiating rt_a100_leaf_rack.
// Ports: inout [39:0] down; inout [20:0] up. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.a100.plane.v1" *) module rt_a100_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [39:0] down,inout wire [20:0] up); rt_a100_leaf_rack rack(.down(down),.up(up)); endmodule
// Composition bound to spec `configured.a100.row.v1` instantiating rt_a100_leaf_plane.
// Ports: inout [319:0] down; inout [167:0] up.
(* rt_spec="configured.a100.row.v1" *)
module rt_a100_leaf_row(inout wire [319:0] down,inout wire [167:0] up);
 genvar p;
 for(p=0;p<8;p=p+1) begin:planes rt_a100_leaf_plane #(.PLANE_ORDINAL(p)) plane(.down(down[p*40+:40]),.up(up[p*21+:21])); end
endmodule
// Composition bound to spec `configured.a100.spine_rack.v1` instantiating
// rt_a100_spine. Ports: inout [63:0] p.
(* rt_spec="configured.a100.spine_rack.v1" *) module rt_a100_spine_rack(inout wire [63:0] p); rt_a100_spine spine(.p(p)); endmodule
// Composition bound to spec `configured.a100.row.v1` instantiating rt_a100_spine_rack.
// Ports: inout [63:0] p.
(* rt_spec="configured.a100.row.v1" *) module rt_a100_spine_row(inout wire [63:0] p); rt_a100_spine_rack rack(.p(p)); endmodule
// Composition bound to spec `configured.a100.plane.v1` instantiating rt_a100_spine_row.
// Ports: inout [63:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.a100.plane.v1" *) module rt_a100_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [63:0] p); rt_a100_spine_row spine_row(.p(p)); endmodule
// Composition instantiating rt_small_dc_decimal_permutation, rt_small_dc_fiber. Ports:
// inout [319:0] computers; inout leaves.
module rt_a100_trunks(inout wire [319:0] computers,leaves);
 wire [319:0] ordered_computers,ordered_leaves;
 genvar r,p,c;
 for(r=0;r<10;r=r+1) begin:racks
  for(p=0;p<8;p=p+1) begin:planes
   rt_small_dc_decimal_permutation #(.FIRST(r*4),.COUNT(4)) order(.logical_ports(ordered_computers[r*32+p*4+:4]),.physical_ports(computers[r*32+p*4+:4]));
  end
 end
 for(p=0;p<8;p=p+1) begin:planes
  rt_small_dc_decimal_permutation #(.COUNT(40)) order(.logical_ports(ordered_leaves[p*40+:40]),.physical_ports(leaves[p*40+:40]));
  for(c=0;c<40;c=c+1) begin:computers
   rt_small_dc_fiber #(.LENGTH_MM(22000)) cable(.a(ordered_computers[(c/4)*32+p*4+c%4]),.b(ordered_leaves[p*40+c]));
  end
 end
endmodule
// Composition bound to spec `configured.a100.hall.v1` instantiating
// rt_a100_compute_row, rt_a100_leaf_row, rt_a100_spine_plane, rt_a100_trunks,
// rt_small_dc_fiber. Ports: none.
(* rt_spec="configured.a100.hall.v1" *)
module rt_a100_hall;
 wire [319:0] computers,down;
 wire [167:0] up;
 wire [511:0] spines;
 genvar r,p,u;
 for(r=0;r<2;r=r+1) begin:rows rt_a100_compute_row #(.ROW(r)) row(.fabric(computers[r*160+:160])); end
 rt_a100_leaf_row leaf_row(.down(down),.up(up));
 rt_a100_trunks trunks(.computers(computers),.leaves(down));
 for(p=0;p<8;p=p+1) begin:planes
  rt_a100_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*64+:64]));
  for(u=0;u<21;u=u+1) begin:uplinks rt_small_dc_fiber #(.LENGTH_MM(28000)) cable(.a(up[p*21+u]),.b(spines[p*64+u])); end
 end
endmodule
// Composition bound to spec `configured.a100.datacenter.v1` instantiating rt_a100_hall.
// Ports: none.
(* rt_spec="configured.a100.datacenter.v1" *) module rt_a100_datacenter; rt_a100_hall HALL(); endmodule
