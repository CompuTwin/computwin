// Preserve the separate structural source's rotating tier allocation, including its
// physical rows. This policy differs from the textbook pod-local Clos library.
(* rt_spec="configured.fat_tree_structure.row.v1" *)
module rt_fts_row(inout wire [7:0] up);
 wire [7:0] computers;
 wire [15:0] leaves;
 genvar r,n;
 generate
  for(r=0;r<4;r=r+1) begin:racks
   rt_fts_computer_rack rack(.p(computers[r*2+:2]));
  end
  for(r=0;r<4;r=r+1) begin:leaf_racks
   rt_fts_leaf_rack rack(.p(leaves[r*4+:4]));
   assign up[r*2+:2]=leaves[r*4+2+:2];
  end
  for(n=0;n<8;n=n+1) begin:attachments
   rt_fts_fiber #(.LENGTH_MM(2000)) cable(.a(computers[n]),.b(leaves[(n%4)*4+n/4]));
  end
 endgenerate
endmodule

(* rt_spec="configured.fat_tree_structure.row.v1" *)
module rt_fts_spine_row(inout wire [31:0] p);
 genvar r; generate for(r=0;r<8;r=r+1) begin:racks
  rt_fts_spine_rack rack(.p(p[r*4+:4]));
 end endgenerate
endmodule

(* rt_spec="configured.fat_tree_structure.row.v1" *)
module rt_fts_core_row(inout wire [15:0] p);
 genvar r; generate for(r=0;r<4;r=r+1) begin:racks
  rt_fts_core_rack rack(.p(p[r*4+:4]));
 end endgenerate
endmodule

(* rt_spec="configured.fat_tree_structure.hall.v1" *)
module rt_fts_hall;
 wire [15:0] leaves,spine_down,spine_up,leaf_targets,core_targets,cores;
 wire [31:0] spines;
 genvar r,s,k;
 generate
  for(r=0;r<2;r=r+1) begin:rows rt_fts_row row(.up(leaves[r*8+:8])); end
  for(s=0;s<8;s=s+1) begin:banks
   assign spine_down[s*2+:2]=spines[s*4+:2];
   assign spine_up[s*2+:2]=spines[s*4+2+:2];
  end
  if(1) begin:with_core rt_fts_core_row core_row(.p(cores)); end
  for(k=0;k<16;k=k+1) begin:links
   rt_fts_fiber #(.LENGTH_MM(5000)) leaf_spine(.a(leaves[k]),.b(leaf_targets[k]));
   rt_fts_fiber #(.LENGTH_MM(10000)) spine_core(.a(spine_up[k]),.b(core_targets[k]));
  end
 endgenerate
 rt_fts_spine_row spine_row(.p(spines));
 rt_rotating_tier_ports #(.SOURCES(8),.DESTINATIONS(8),.LINKS_PER_SOURCE(2),.PORTS_PER_DESTINATION(2))
  lower_map(.source_side(leaf_targets),.destination_side(spine_down));
 rt_rotating_tier_ports #(.SOURCES(8),.DESTINATIONS(4),.LINKS_PER_SOURCE(2),.PORTS_PER_DESTINATION(4))
  upper_map(.source_side(core_targets),.destination_side(cores));
endmodule

(* rt_spec="configured.fat_tree_structure.datacenter.v1" *)
module rt_fts_datacenter; rt_fts_hall HALL(); endmodule
module design; rt_fts_datacenter DC(); endmodule
