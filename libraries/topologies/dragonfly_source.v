// Four source-configured groups. Router p0..p2 are local, p3 global,
// p4..p11 are the maximum endpoint bank; p12..p31 remain explicit spare capacity.
(* rt_spec="configured.dragonfly.group.v1" *)
module rt_source_df_group #(parameter RACKS_PER_GROUP=4)(inout wire [15:0] network);
 wire [RACKS_PER_GROUP*8-1:0] endpoints;
 wire [31:0] down;
 genvar r;
 generate
  for(r=0;r<RACKS_PER_GROUP;r=r+1) begin:racks
   rt_source_df_computer_rack rack(.p(endpoints[r*8+:8]));
  end
  for(r=0;r<4;r=r+1) begin:routers
   wire [31:0] p;
   rt_source_df_router_rack rack(.p(p));
   assign network[r*4+:4]=p[0+:4];
   assign down[r*8+:8]=p[4+:8];
  end
 endgenerate
 wire [RACKS_PER_GROUP*8-1:0] attached;
 rt_rotating_tier_ports #(.SOURCES(RACKS_PER_GROUP*8),.DESTINATIONS(4),
  .LINKS_PER_SOURCE(1),.PORTS_PER_DESTINATION(8)) attachments(
  .source_side(attached),.destination_side(down));
 genvar e; generate for(e=0;e<RACKS_PER_GROUP*8;e=e+1) begin:endpoint_cables
  rt_source_df_fiber #(.LENGTH_MM(2000)) cable(.a(endpoints[e]),.b(attached[e]));
 end endgenerate
endmodule

// Four rt_source_df_group groups joined by rt_dragonfly_ports (four routers per
// group, one link per group pair): 24 local links of 2 m, then 6 global links of
// 10 m. RACKS_PER_GROUP outside 1..4 elaborates
// rt_error_source_dragonfly_rack_population.
(* rt_spec="configured.dragonfly.hall.v1" *)
module rt_source_df_hall #(parameter RACKS_PER_GROUP=4);
 wire [63:0] network;
 genvar g; generate
  if(RACKS_PER_GROUP<1 || RACKS_PER_GROUP>4) begin:invalid
   rt_error_source_dragonfly_rack_population fail();
  end
  for(g=0;g<4;g=g+1) begin:groups
   rt_source_df_group #(.RACKS_PER_GROUP(RACKS_PER_GROUP)) group(.network(network[g*16+:16]));
  end
 endgenerate
 wire [29:0] cable_a,cable_b;
 rt_dragonfly_ports #(.GROUPS(4),.ROUTERS(4),.LINKS_PER_PAIR(1),
  .GLOBAL_PORTS_PER_ROUTER(1),.PORTS_PER_ROUTER(4))
  topology(.ports(network),.a(cable_a),.b(cable_b));
 genvar c; generate for(c=0;c<30;c=c+1) begin:fabric_cables
  rt_source_df_fiber #(.LENGTH_MM(c<24 ? 2000 : 10000)) cable(.a(cable_a[c]),.b(cable_b[c]));
 end endgenerate
endmodule

// Datacenter wrapper holding one rt_source_df_hall named HALL.
(* rt_spec="configured.dragonfly.datacenter.v1" *)
module rt_source_df_datacenter #(parameter RACKS_PER_GROUP=4);
 rt_source_df_hall #(.RACKS_PER_GROUP(RACKS_PER_GROUP)) HALL();
endmodule
