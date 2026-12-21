// Configured source sketch, not a Google hardware or whole-fabric claim.

// Black-box leaf cell bound to spec `configured.jupiter.source.computer.v1`. Ports:
// inout [1:0] p.
(* blackbox, rt_spec="configured.jupiter.source.computer.v1" *)
module rt_jupiter_source_computer(inout wire [1:0] p);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.leaf.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.jupiter.source.leaf.v1" *)
module rt_jupiter_source_leaf(inout wire [63:0] p);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.spine.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.jupiter.source.spine.v1" *)
module rt_jupiter_source_spine(inout wire [63:0] p);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.core.v1`. Ports:
// inout [63:0] p.
(* blackbox, rt_spec="configured.jupiter.source.core.v1" *)
module rt_jupiter_source_core(inout wire [63:0] p);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.panel32.v1`. Ports:
// inout [31:0] front; inout back.
(* blackbox, rt_spec="configured.jupiter.source.panel32.v1" *)
module rt_jupiter_source_panel32(inout wire [31:0] front,back);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.panel256.v1`. Ports:
// inout [255:0] front; inout back.
(* blackbox, rt_spec="configured.jupiter.source.panel256.v1" *)
module rt_jupiter_source_panel256(inout wire [255:0] front,back);endmodule

// Black-box leaf cell bound to spec `configured.jupiter.source.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.jupiter.source.fiber.v1" *)
module rt_jupiter_source_fiber #(parameter LENGTH_MM=0)(inout wire a,b);endmodule

// Composition bound to spec `configured.jupiter.source.compute_rack.v1` instantiating
// rt_jupiter_source_computer, rt_jupiter_source_fiber, rt_jupiter_source_panel32,
// rt_small_dc_decimal_permutation. Ports: inout [31:0] p. Parameters: INDEX=0.
(* rt_spec="configured.jupiter.source.compute_rack.v1" *)
module rt_jupiter_source_compute_rack #(parameter INDEX=0)(inout wire [31:0] p);
 wire [31:0] nics,front,ordered;rt_jupiter_source_panel32 panel(.front(front),.back(p));
 genvar n,k;
 for(k=0;k<2;k=k+1)begin:orders
 rt_small_dc_decimal_permutation #(.FIRST(INDEX*16),.COUNT(16)) order(.logical_ports(ordered[k*16+:16]),.physical_ports(front[k*16+:16]));end
 for(n=0;n<16;n=n+1)begin:nodes
 rt_jupiter_source_computer node(.p(nics[n*2+:2]));
 for(k=0;k<2;k=k+1)begin:patches rt_jupiter_source_fiber #(.LENGTH_MM(1000)) cable(.a(nics[n*2+k]),.b(ordered[k*16+n]));end
 end
endmodule

// Composition bound to spec `configured.jupiter.source.leaf_rack.v1` instantiating
// rt_jupiter_source_fiber, rt_jupiter_source_leaf, rt_jupiter_source_panel256,
// rt_small_dc_decimal_permutation. Ports: inout [255:0] back; inout up.
(* rt_spec="configured.jupiter.source.leaf_rack.v1" *)
module rt_jupiter_source_leaf_rack(inout wire [255:0] back,up);
 wire [255:0] front,ordered;wire [511:0] ports;
 rt_jupiter_source_panel256 panel(.front(front),.back(back));
 genvar l,p,c;
 for(l=0;l<8;l=l+1)begin:leaves rt_jupiter_source_leaf leaf(.p(ports[l*64+:64]));assign up[l*32+:32]=ports[l*64+32+:32];end
 for(p=0;p<2;p=p+1)begin:planes
 rt_small_dc_decimal_permutation #(.COUNT(128)) order(.logical_ports(ordered[p*128+:128]),.physical_ports(front[p*128+:128]));
 for(c=0;c<128;c=c+1)begin:patches rt_jupiter_source_fiber #(.LENGTH_MM(1000)) cable(.a(ordered[p*128+c]),.b(ports[((c%4)*2+p)*64+c/4]));end
 end
endmodule

// Composition bound to spec `configured.jupiter.source.spine_rack.v1` instantiating
// rt_jupiter_source_spine. Ports: inout [511:0] p.
(* rt_spec="configured.jupiter.source.spine_rack.v1" *)
module rt_jupiter_source_spine_rack(inout wire [511:0] p);genvar i;for(i=0;i<8;i=i+1)begin:spines rt_jupiter_source_spine spine(.p(p[i*64+:64]));end endmodule

// Composition bound to spec `configured.jupiter.source.row.v1` instantiating
// rt_jupiter_source_spine_rack. Ports: inout [511:0] p.
(* rt_spec="configured.jupiter.source.row.v1" *)
module rt_jupiter_source_spine_row(inout wire [511:0] p);rt_jupiter_source_spine_rack rack(.p(p));endmodule

// Composition bound to spec `configured.jupiter.source.core_rack.v1` instantiating
// rt_jupiter_source_core. Ports: inout [255:0] p.
(* rt_spec="configured.jupiter.source.core_rack.v1" *)
module rt_jupiter_source_core_rack(inout wire [255:0] p);genvar i;for(i=0;i<4;i=i+1)begin:cores rt_jupiter_source_core core(.p(p[i*64+:64]));end endmodule

// Composition bound to spec `configured.jupiter.source.row.v1` instantiating
// rt_jupiter_source_core_rack. Ports: inout [255:0] p.
(* rt_spec="configured.jupiter.source.row.v1" *)
module rt_jupiter_source_core_row(inout wire [255:0] p);rt_jupiter_source_core_rack rack(.p(p));endmodule

// Composition bound to spec `configured.jupiter.source.row.v1` instantiating
// rt_jupiter_source_compute_rack, rt_jupiter_source_fiber, rt_jupiter_source_leaf_rack,
// rt_small_dc_decimal_permutation. Ports: inout [255:0] up.
(* rt_spec="configured.jupiter.source.row.v1" *)
module rt_jupiter_source_row(inout wire [255:0] up);
 wire [255:0] endpoints,ordered_endpoints,back,ordered_back;
 rt_jupiter_source_leaf_rack leaf_rack(.back(back),.up(up));
 genvar r,p,c;
 for(r=0;r<8;r=r+1)begin:racks
 rt_jupiter_source_compute_rack #(.INDEX(r)) rack(.p(endpoints[r*32+:32]));
 for(p=0;p<2;p=p+1)begin:orders rt_small_dc_decimal_permutation #(.FIRST(r*16),.COUNT(16)) order(.logical_ports(ordered_endpoints[r*32+p*16+:16]),.physical_ports(endpoints[r*32+p*16+:16]));end
 end
 for(p=0;p<2;p=p+1)begin:planes
 rt_small_dc_decimal_permutation #(.COUNT(128)) order(.logical_ports(ordered_back[p*128+:128]),.physical_ports(back[p*128+:128]));
 for(c=0;c<128;c=c+1)begin:trunks rt_jupiter_source_fiber #(.LENGTH_MM(2000)) cable(.a(ordered_endpoints[(c/16)*32+p*16+c%16]),.b(ordered_back[p*128+c]));end
 end
endmodule

// Composition bound to spec `configured.jupiter.source.plane.v1` instantiating
// rt_jupiter_source_core_row, rt_jupiter_source_spine_row. Ports: inout [511:0] spines;
// inout [255:0] cores. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.jupiter.source.plane.v1" *)
module rt_jupiter_source_network_plane #(parameter PLANE_ORDINAL=-1)(inout wire [511:0] spines,inout wire [255:0] cores);rt_jupiter_source_spine_row spine_row(.p(spines));rt_jupiter_source_core_row core_row(.p(cores));endmodule

// Composition bound to spec `configured.jupiter.source.hall.v1` instantiating
// rt_jupiter_source_fiber, rt_jupiter_source_network_plane, rt_jupiter_source_row.
// Ports: none.
(* rt_spec="configured.jupiter.source.hall.v1" *)
module rt_jupiter_source_hall;
 wire [511:0] leaves;wire [1023:0] spines;wire [511:0] cores;
 genvar r,p,l,k,s;
 for(r=0;r<2;r=r+1)begin:rows rt_jupiter_source_row row(.up(leaves[r*256+:256]));end
 for(p=0;p<2;p=p+1)begin:planes rt_jupiter_source_network_plane #(.PLANE_ORDINAL(p)) plane(.spines(spines[p*512+:512]),.cores(cores[p*256+:256]));end
 for(r=0;r<2;r=r+1)begin:lower_rows
 for(l=0;l<8;l=l+1)begin:leaf_links
 for(k=0;k<32;k=k+1)begin:links
 rt_jupiter_source_fiber #(.LENGTH_MM(15000)) cable(.a(leaves[r*256+l*32+k]),.b(spines[(l%2)*512+((r*4+l/2+k)%8)*64+(r*4+l/2)*4+k/8]));
 end end end
 for(p=0;p<2;p=p+1)begin:upper_planes
 for(s=0;s<8;s=s+1)begin:spine_links
 for(k=0;k<32;k=k+1)begin:links
 rt_jupiter_source_fiber #(.LENGTH_MM(30000)) cable(.a(spines[p*512+s*64+32+k]),.b(cores[p*256+((s+k)%4)*64+s*8+k/4]));
 end end end
endmodule

// Composition bound to spec `configured.jupiter.source.datacenter.v1` instantiating
// rt_jupiter_source_hall. Ports: none.
(* rt_spec="configured.jupiter.source.datacenter.v1" *)
module rt_jupiter_source_datacenter;rt_jupiter_source_hall HALL();endmodule
