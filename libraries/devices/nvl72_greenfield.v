// Distinct configured greenfield-fill assembly. No vendor ASIC/CPU inventory is inferred.
(* blackbox, rt_spec="configured.greenfield.gpu.v1" *) module rt_greenfield_gpu(inout wire [17:0] nvlink); endmodule
(* blackbox, rt_spec="configured.greenfield.nvswitch.v1" *) module rt_greenfield_nvswitch(inout wire [143:0] p); endmodule
(* blackbox, rt_spec="configured.greenfield.incidence.v1" *) module rt_greenfield_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.greenfield.leaf.v1" *) module rt_greenfield_leaf(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="configured.greenfield.spine.v1" *) module rt_greenfield_spine(inout wire [127:0] p); endmodule
(* blackbox, rt_spec="configured.greenfield.panel144.v1" *) module rt_greenfield_panel144(inout wire [143:0] front,back); endmodule
(* blackbox, rt_spec="configured.greenfield.leaf_panel.v1" *) module rt_greenfield_leaf_panel #(parameter POSITIONS=58)(inout wire [POSITIONS-1:0] front,back); endmodule
(* blackbox, rt_spec="configured.greenfield.cooling.v1" *) module rt_greenfield_cooling; endmodule
(* blackbox, rt_spec="configured.greenfield.power.v1" *) module rt_greenfield_power; endmodule
(* blackbox, rt_spec="configured.greenfield.fiber.v1" *) module rt_greenfield_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Stable lexical source endpoint ordering, including each distinct breakout face.
module rt_greenfield_panel_order #(parameter FIRST=0,STEP=1,COUNT=1)(inout wire [COUNT-1:0] logical_ports,physical_ports);
 function integer before;
  input integer a,b; integer pa,pb,da,db,done;
  begin pa=1;pb=1;done=0;before=0;
   while(a/pa>=10) pa=pa*10; while(b/pb>=10) pb=pb*10;
   while(!done) begin da=(a/pa)%10;db=(b/pb)%10;
    if(da!=db) begin before=(da<db);done=1;end
    else if(pa==1 || pb==1) begin before=(pa==1 && pb!=1);done=1;end
    else begin pa=pa/10;pb=pb/10;end
   end
  end
 endfunction
 function integer rank;
  input integer index; integer j,a,b;
  begin rank=0;b=FIRST+index*STEP;
   for(j=0;j<COUNT;j=j+1) begin a=FIRST+j*STEP;
    if(before(a,b) || (a==b && j<index)) rank=rank+1;
   end
  end
 endfunction
 genvar i;for(i=0;i<COUNT;i=i+1) begin:positions assign logical_ports[i]=physical_ports[rank(i)];end
endmodule

// Composition bound to spec `configured.greenfield.computer.v1` instantiating
// rt_greenfield_gpu. Ports: inout [7:0] uplink; inout [71:0] nvlink.
(* rt_spec="configured.greenfield.computer.v1" *)
module rt_greenfield_computer(inout wire [7:0] uplink,inout wire [71:0] nvlink);
 genvar g;for(g=0;g<4;g=g+1) begin:gpus rt_greenfield_gpu chip(.nvlink(nvlink[g*18+:18]));end
endmodule
// Composition bound to spec `configured.greenfield.compute_rack.v1` instantiating
// rt_full_bipartite_ports, rt_greenfield_computer, rt_greenfield_cooling,
// rt_greenfield_fiber, rt_greenfield_incidence, rt_greenfield_nvswitch,
// rt_greenfield_panel144, rt_greenfield_panel_order, rt_greenfield_power. Ports:
// inout [143:0] fabric. Parameters: GLOBAL_RACK=0.
(* rt_spec="configured.greenfield.compute_rack.v1" *)
module rt_greenfield_compute_rack #(parameter GLOBAL_RACK=0)(inout wire [143:0] fabric);
 wire [143:0] nics,front;wire [1295:0] gpu_links;
 wire [647:0] linked0,linked1,trays0,trays1;
 rt_greenfield_panel144 panel(.front(front),.back(fabric));
 rt_greenfield_cooling cooling();
 rt_full_bipartite_ports #(.LEFT(72),.RIGHT(9)) pairing0(.left(linked0),.right(trays0));
 rt_full_bipartite_ports #(.LEFT(72),.RIGHT(9)) pairing1(.left(linked1),.right(trays1));
 genvar c,s,g,p,k;
 for(c=0;c<18;c=c+1) begin:computers rt_greenfield_computer unit(.uplink(nics[c*8+:8]),.nvlink(gpu_links[c*72+:72]));end
 for(s=0;s<8;s=s+1) begin:powers rt_greenfield_power shelf();end
 for(s=0;s<9;s=s+1) begin:trays
  wire [143:0] ports,numeric;rt_greenfield_nvswitch unit(.p(ports));
  for(g=0;g<72;g=g+1) begin:gpus assign numeric[g*2]=trays0[s*72+g];assign numeric[g*2+1]=trays1[s*72+g];end
  // The original allocates switch terminals by lexical compute name: 0,1,10..17,2..9.
  // Reuse the ordinary decimal-order primitive independently for each GPU/lane ordinal.
  for(k=0;k<8;k=k+1) begin:source_order
   wire [17:0] unordered,ordered;
   rt_greenfield_panel_order #(.COUNT(18)) order(.logical_ports(unordered),.physical_ports(ordered));
   for(c=0;c<18;c=c+1) begin:computes assign unordered[c]=numeric[c*8+k];assign ports[c*8+k]=ordered[c];end
  end
 end
 for(g=0;g<72;g=g+1) begin:gpu_pairs
  for(s=0;s<9;s=s+1) begin:trays
   rt_greenfield_incidence ordinal0(.a(gpu_links[g*18+s*2]),.b(linked0[g*9+s]));
   rt_greenfield_incidence ordinal1(.a(gpu_links[g*18+s*2+1]),.b(linked1[g*9+s]));
  end
 end
 for(p=0;p<4;p=p+1) begin:planes
  wire [35:0] ordered;rt_greenfield_panel_order #(.FIRST(GLOBAL_RACK*36),.COUNT(36)) order(.logical_ports(ordered),.physical_ports(front[p*36+:36]));
  for(k=0;k<36;k=k+1) begin:patches rt_greenfield_fiber #(.LENGTH_MM(1000)) cable(.a(nics[(k/2)*8+p*2+k%2]),.b(ordered[k]));end
 end
endmodule
// Composition bound to spec `configured.greenfield.row.v1` instantiating
// rt_greenfield_compute_rack. Ports: inout [RACKS_PER_ROW*144-1:0] fabric. Parameters:
// ROW=0, RACKS_PER_ROW=4.
(* rt_spec="configured.greenfield.row.v1" *)
module rt_greenfield_compute_row #(parameter ROW=0,RACKS_PER_ROW=4)(inout wire [RACKS_PER_ROW*144-1:0] fabric);
 genvar r;for(r=0;r<RACKS_PER_ROW;r=r+1) begin:racks rt_greenfield_compute_rack #(.GLOBAL_RACK(ROW*RACKS_PER_ROW+r)) rack(.fabric(fabric[r*144+:144]));end
endmodule
// Composition bound to spec `configured.greenfield.leaf_rack.v1` instantiating
// rt_greenfield_fiber, rt_greenfield_leaf, rt_greenfield_leaf_panel,
// rt_greenfield_panel_order. Ports: inout [POSITIONS-1:0] down; inout up. Parameters:
// LEAF=0, LEAVES=5, ENDPOINTS=288, POSITIONS=58.
(* rt_spec="configured.greenfield.leaf_rack.v1" *)
module rt_greenfield_leaf_rack #(parameter LEAF=0,LEAVES=5,ENDPOINTS=288,POSITIONS=58)(inout wire [POSITIONS-1:0] down,up);
 localparam ACTIVE=(ENDPOINTS+LEAVES-1-LEAF)/LEAVES;
 wire [POSITIONS-1:0] front;wire [ACTIVE-1:0] ordered;wire [127:0] p;
 rt_greenfield_leaf_panel #(.POSITIONS(POSITIONS)) panel(.front(front),.back(down));rt_greenfield_leaf leaf(.p(p));
 assign up=p[64+:POSITIONS];
 rt_greenfield_panel_order #(.FIRST(LEAF),.STEP(LEAVES),.COUNT(ACTIVE)) order(.logical_ports(ordered),.physical_ports(front[0+:ACTIVE]));
 genvar i;for(i=0;i<ACTIVE;i=i+1) begin:patches rt_greenfield_fiber #(.LENGTH_MM(1000)) cable(.a(p[i]),.b(ordered[i]));end
endmodule
// Composition bound to spec `configured.greenfield.plane.v1` instantiating
// rt_greenfield_leaf_rack. Ports: inout [LEAVES*POSITIONS-1:0] down; inout up.
// Parameters: PLANE_ORDINAL=-1, LEAVES=5, ENDPOINTS=288, POSITIONS=58.
(* rt_spec="configured.greenfield.plane.v1" *)
module rt_greenfield_leaf_plane #(parameter PLANE_ORDINAL=-1,LEAVES=5,ENDPOINTS=288,POSITIONS=58)(inout wire [LEAVES*POSITIONS-1:0] down,up);
 genvar l;for(l=0;l<LEAVES;l=l+1) begin:racks rt_greenfield_leaf_rack #(.LEAF(l),.LEAVES(LEAVES),.ENDPOINTS(ENDPOINTS),.POSITIONS(POSITIONS)) rack(.down(down[l*POSITIONS+:POSITIONS]),.up(up[l*POSITIONS+:POSITIONS]));end
endmodule
// Composition bound to spec `configured.greenfield.row.v1` instantiating
// rt_greenfield_leaf_plane. Ports: inout [4*LEAVES*POSITIONS-1:0] down; inout up.
// Parameters: LEAVES=5, ENDPOINTS=288, POSITIONS=58.
(* rt_spec="configured.greenfield.row.v1" *)
module rt_greenfield_leaf_row #(parameter LEAVES=5,ENDPOINTS=288,POSITIONS=58)(inout wire [4*LEAVES*POSITIONS-1:0] down,up);
 genvar p;for(p=0;p<4;p=p+1) begin:planes rt_greenfield_leaf_plane #(.PLANE_ORDINAL(p),.LEAVES(LEAVES),.ENDPOINTS(ENDPOINTS),.POSITIONS(POSITIONS)) plane(.down(down[p*LEAVES*POSITIONS+:LEAVES*POSITIONS]),.up(up[p*LEAVES*POSITIONS+:LEAVES*POSITIONS]));end
endmodule
// Composition bound to spec `configured.greenfield.spine_rack.v1` instantiating
// rt_greenfield_spine. Ports: inout [127:0] p.
(* rt_spec="configured.greenfield.spine_rack.v1" *) module rt_greenfield_spine_rack(inout wire [127:0] p);rt_greenfield_spine spine(.p(p));endmodule
// Composition bound to spec `configured.greenfield.row.v1` instantiating
// rt_greenfield_spine_rack. Ports: inout [SPINES*128-1:0] p. Parameters: SPINES=3.
(* rt_spec="configured.greenfield.row.v1" *) module rt_greenfield_spine_row #(parameter SPINES=3)(inout wire [SPINES*128-1:0] p);genvar s;for(s=0;s<SPINES;s=s+1) begin:racks rt_greenfield_spine_rack rack(.p(p[s*128+:128]));end endmodule
// Composition bound to spec `configured.greenfield.plane.v1` instantiating
// rt_greenfield_spine_row. Ports: inout [SPINES*128-1:0] p. Parameters:
// PLANE_ORDINAL=-1, SPINES=3.
(* rt_spec="configured.greenfield.plane.v1" *) module rt_greenfield_spine_plane #(parameter PLANE_ORDINAL=-1,SPINES=3)(inout wire [SPINES*128-1:0] p);rt_greenfield_spine_row #(.SPINES(SPINES)) spine_row(.p(p));endmodule
// Composition instantiating rt_greenfield_fiber, rt_greenfield_panel_order. Ports:
// inout [RACKS*144-1:0] computers; inout [4*LEAVES*POSITIONS-1:0] leaves. Parameters:
// RACKS=8, LEAVES=5, POSITIONS=58.
module rt_greenfield_trunks #(parameter RACKS=8,LEAVES=5,POSITIONS=58)(inout wire [RACKS*144-1:0] computers,inout wire [4*LEAVES*POSITIONS-1:0] leaves);
 localparam ENDPOINTS=RACKS*36;wire [RACKS*144-1:0] ordered_computers;wire [4*LEAVES*POSITIONS-1:0] ordered_leaves;
 genvar r,p,l,c;
 for(r=0;r<RACKS;r=r+1) begin:racks for(p=0;p<4;p=p+1) begin:planes rt_greenfield_panel_order #(.FIRST(r*36),.COUNT(36)) order(.logical_ports(ordered_computers[r*144+p*36+:36]),.physical_ports(computers[r*144+p*36+:36]));end end
 for(p=0;p<4;p=p+1) begin:planes
  for(l=0;l<LEAVES;l=l+1) begin:leaf_orders
   localparam ACTIVE=(ENDPOINTS+LEAVES-1-l)/LEAVES;
   rt_greenfield_panel_order #(.FIRST(l),.STEP(LEAVES),.COUNT(ACTIVE)) order(.logical_ports(ordered_leaves[p*LEAVES*POSITIONS+l*POSITIONS+:ACTIVE]),.physical_ports(leaves[p*LEAVES*POSITIONS+l*POSITIONS+:ACTIVE]));
  end
  for(c=0;c<ENDPOINTS;c=c+1) begin:terminals rt_greenfield_fiber #(.LENGTH_MM(10000)) cable(.a(ordered_computers[(c/36)*144+p*36+c%36]),.b(ordered_leaves[p*LEAVES*POSITIONS+(c%LEAVES)*POSITIONS+c/LEAVES]));end
 end
endmodule
// Composition bound to spec `configured.greenfield.hall.v1` instantiating
// rt_greenfield_compute_row, rt_greenfield_fiber, rt_greenfield_leaf_row,
// rt_greenfield_spine_plane, rt_greenfield_trunks, rt_rotating_tier_ports. Ports: none.
// Parameters: RACKS_PER_ROW=4, ROWS=2. Invalid parameters elaborate
// rt_error_greenfield_positive_layout.
(* rt_spec="configured.greenfield.hall.v1" *)
module rt_greenfield_hall #(parameter RACKS_PER_ROW=4,ROWS=2);
 localparam RACKS=ROWS*RACKS_PER_ROW,ENDPOINTS=RACKS*36,LEAVES=(ENDPOINTS+63)/64,POSITIONS=(ENDPOINTS+LEAVES-1)/LEAVES,SPINES=(LEAVES*POSITIONS+127)/128;
 if(RACKS_PER_ROW<1 || ROWS<1) begin:invalid rt_error_greenfield_positive_layout fail();end
 wire [RACKS*144-1:0] computers;wire [4*LEAVES*POSITIONS-1:0] down,up;
 genvar r,p,u;
 for(r=0;r<ROWS;r=r+1) begin:rows rt_greenfield_compute_row #(.ROW(r),.RACKS_PER_ROW(RACKS_PER_ROW)) row(.fabric(computers[r*RACKS_PER_ROW*144+:RACKS_PER_ROW*144]));end
 rt_greenfield_leaf_row #(.LEAVES(LEAVES),.ENDPOINTS(ENDPOINTS),.POSITIONS(POSITIONS)) leaf_row(.down(down),.up(up));
 rt_greenfield_trunks #(.RACKS(RACKS),.LEAVES(LEAVES),.POSITIONS(POSITIONS)) trunks(.computers(computers),.leaves(down));
 for(p=0;p<4;p=p+1) begin:planes
  wire [SPINES*128-1:0] spines;wire [LEAVES*POSITIONS-1:0] mapped;
  rt_greenfield_spine_plane #(.PLANE_ORDINAL(p),.SPINES(SPINES)) plane(.p(spines));
  rt_rotating_tier_ports #(.SOURCES(LEAVES),.DESTINATIONS(SPINES),.LINKS_PER_SOURCE(POSITIONS),.PORTS_PER_DESTINATION(128)) stripe(.source_side(mapped),.destination_side(spines));
  for(u=0;u<LEAVES*POSITIONS;u=u+1) begin:uplinks rt_greenfield_fiber #(.LENGTH_MM(24000)) cable(.a(up[p*LEAVES*POSITIONS+u]),.b(mapped[u]));end
 end
endmodule
// Composition bound to spec `configured.greenfield.datacenter.v1` instantiating
// rt_greenfield_hall. Ports: none. Parameters: RACKS_PER_ROW=4, ROWS=2.
(* rt_spec="configured.greenfield.datacenter.v1" *) module rt_greenfield_datacenter #(parameter RACKS_PER_ROW=4,ROWS=2);rt_greenfield_hall #(.RACKS_PER_ROW(RACKS_PER_ROW),.ROWS(ROWS)) HALL();endmodule
