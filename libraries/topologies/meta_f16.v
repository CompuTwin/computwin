// A reusable row with 32 endpoints and explicitly selected leaf rack population.
(* rt_spec="configured.meta_f16.row.v1" *)
module rt_meta_f16_row #(parameter LEAF_RACKS=1)(inout wire [LEAF_RACKS*512-1:0] up);
 localparam LEAVES_PER_PLANE=LEAF_RACKS*2;
 wire [511:0] endpoints;
 wire [LEAF_RACKS*4096-1:0] leaves;
 genvar r,n,p,k,l;
 if(LEAF_RACKS<1 || LEAF_RACKS>16) begin:invalid
  rt_error_meta_f16_leaf_population fail();
 end
 for(r=0;r<16;r=r+1) begin:racks
  rt_meta_f16_compute_rack unit(.p(endpoints[r*32+:32]));
 end
 for(r=0;r<LEAF_RACKS;r=r+1) begin:leaf_racks
  rt_meta_f16_leaf_rack unit(.p(leaves[r*4096+:4096]));
 end
 for(n=0;n<32;n=n+1) begin:computers
  for(p=0;p<16;p=p+1) begin:planes
   rt_meta_f16_fiber #(.LENGTH_MM(15000)) cable(
    .a(endpoints[n*16+p]),
    .b(leaves[((n%LEAVES_PER_PLANE)*16+p)*128+n/LEAVES_PER_PLANE]));
  end
 end
 for(l=0;l<LEAF_RACKS*32;l=l+1) begin:uplinks
  assign up[l*16+:16]=leaves[l*128+64+:16];
 end
endmodule
// Composition bound to spec `configured.meta_f16.row.v1` instantiating
// rt_meta_f16_spine_rack. Ports: inout [2047:0] p.
(* rt_spec="configured.meta_f16.row.v1" *)
module rt_meta_f16_spine_row(inout wire [2047:0] p);
 rt_meta_f16_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `configured.meta_f16.plane.v1` instantiating
// rt_meta_f16_spine_row. Ports: inout [2047:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.meta_f16.plane.v1" *)
module rt_meta_f16_plane #(parameter PLANE_ORDINAL=-1)(inout wire [2047:0] p);
 rt_meta_f16_spine_row spine_row(.p(p));
endmodule
// Composition bound to spec `configured.meta_f16.hall.v1` instantiating
// rt_meta_f16_fiber, rt_meta_f16_plane, rt_meta_f16_row, rt_rotating_tier_ports. Ports:
// none.
(* rt_spec="configured.meta_f16.hall.v1" *)
module rt_meta_f16_hall;
 wire [4095:0] up;
 genvar r,p,l,k;
 for(r=0;r<2;r=r+1) begin:rows
  localparam COUNT=(r==0)?7:1;
  localparam OFFSET=(r==0)?0:3584;
  rt_meta_f16_row #(.LEAF_RACKS(COUNT)) row(.up(up[OFFSET+:COUNT*512]));
 end
 for(p=0;p<16;p=p+1) begin:planes
  wire [2047:0] spine_ports;
  wire [255:0] targets;
  rt_meta_f16_plane #(.PLANE_ORDINAL(p)) plane(.p(spine_ports));
  rt_rotating_tier_ports #(.SOURCES(16),.DESTINATIONS(16),.LINKS_PER_SOURCE(16),.PORTS_PER_DESTINATION(128)) distribution(
   .source_side(targets),.destination_side(spine_ports));
  for(l=0;l<16;l=l+1) begin:leaves
   for(k=0;k<16;k=k+1) begin:uplinks
    rt_meta_f16_fiber #(.LENGTH_MM(45000)) cable(.a(up[(l*16+p)*16+k]),.b(targets[l*16+k]));
   end
  end
 end
endmodule
// Composition bound to spec `configured.meta_f16.datacenter.v1` instantiating
// rt_meta_f16_hall. Ports: none.
(* rt_spec="configured.meta_f16.datacenter.v1" *)
module rt_meta_f16_datacenter;
 rt_meta_f16_hall HALL();
endmodule
