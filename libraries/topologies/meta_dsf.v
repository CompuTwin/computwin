// Each row owns eight rails and up to eight eight-computer racks.
(* rt_spec="configured.meta_dsf.row.v1" *)
module rt_meta_dsf_row #(parameter COMPUTE_RACKS=8, PATCH_PANEL=0)(inout wire [511:0] up);
 wire [COMPUTE_RACKS*64-1:0] endpoints;
 wire [1023:0] leaves;
 genvar r,n,p;
 if(COMPUTE_RACKS<1 || COMPUTE_RACKS>8) begin:invalid
  rt_error_meta_dsf_compute_population fail();
 end
 for(r=0;r<COMPUTE_RACKS;r=r+1) begin:racks
  rt_meta_dsf_compute_rack #(.PATCH_PANEL(PATCH_PANEL)) unit(.p(endpoints[r*64+:64]));
 end
 for(r=0;r<1;r=r+1) begin:leaf_racks
  rt_meta_dsf_leaf_rack unit(.p(leaves));
 end
 for(n=0;n<COMPUTE_RACKS*8;n=n+1) begin:computers
  for(p=0;p<8;p=p+1) begin:planes
   rt_meta_dsf_fiber cable(.a(endpoints[n*8+p]),.b(leaves[p*128+n]));
  end
 end
 for(p=0;p<8;p=p+1) begin:uplinks
  assign up[p*64+:64]=leaves[p*128+64+:64];
 end
endmodule
// Composition bound to spec `configured.meta_dsf.row.v1` instantiating
// rt_meta_dsf_spine_rack. Ports: inout [255:0] p.
(* rt_spec="configured.meta_dsf.row.v1" *)
module rt_meta_dsf_spine_row(inout wire [255:0] p);
 rt_meta_dsf_spine_rack rack(.p(p));
endmodule
// Composition bound to spec `configured.meta_dsf.plane.v1` instantiating
// rt_meta_dsf_spine_row. Ports: inout [255:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.meta_dsf.plane.v1" *)
module rt_meta_dsf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [255:0] p);
 rt_meta_dsf_spine_row spine_row(.p(p));
endmodule
// Two 128-port spines per rail can serve up to four 64-uplink leaves.
(* rt_spec="configured.meta_dsf.hall.v1" *)
module rt_meta_dsf_hall #(parameter ROWS=4, COMPUTE_RACKS=8, PATCH_PANEL=0);
 wire [ROWS*512-1:0] up;
 genvar r,p,l,k;
 if(ROWS<1 || ROWS>4) begin:invalid
  rt_error_meta_dsf_row_population fail();
 end
 for(r=0;r<ROWS;r=r+1) begin:rows
  rt_meta_dsf_row #(.COMPUTE_RACKS(COMPUTE_RACKS),.PATCH_PANEL(PATCH_PANEL)) row(.up(up[r*512+:512]));
 end
 for(p=0;p<8;p=p+1) begin:planes
  wire [255:0] spine_ports;
  wire [ROWS*64-1:0] targets;
  rt_meta_dsf_plane #(.PLANE_ORDINAL(p)) plane(.p(spine_ports));
  rt_rotating_tier_ports #(.SOURCES(ROWS),.DESTINATIONS(2),.LINKS_PER_SOURCE(64),.PORTS_PER_DESTINATION(128)) distribution(
   .source_side(targets),.destination_side(spine_ports));
  for(l=0;l<ROWS;l=l+1) begin:leaves
   for(k=0;k<64;k=k+1) begin:uplinks
    rt_meta_dsf_fiber #(.LENGTH_MM(10000)) cable(.a(up[(l*8+p)*64+k]),.b(targets[l*64+k]));
   end
  end
 end
endmodule
// Composition bound to spec `configured.meta_dsf.datacenter.v1` instantiating
// rt_meta_dsf_hall. Ports: none.
(* rt_spec="configured.meta_dsf.datacenter.v1" *)
module rt_meta_dsf_datacenter;
 rt_meta_dsf_hall HALL();
endmodule
