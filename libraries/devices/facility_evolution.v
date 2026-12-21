// Full configured32-computer facility fabric shared by both evolution examples.
(* blackbox, rt_spec="configured.facility_evolution.computer.v1" *) module rt_facility_computer(inout wire p); endmodule
(* blackbox, rt_spec="configured.facility_evolution.leaf.v1" *) module rt_facility_leaf(inout wire [15:0] p); endmodule
(* blackbox, rt_spec="configured.facility_evolution.spine.v1" *) module rt_facility_spine(inout wire [31:0] p); endmodule
(* blackbox, rt_spec="configured.facility_evolution.panel4.v1" *) module rt_facility_panel4(inout wire [3:0] front,back); endmodule
(* blackbox, rt_spec="configured.facility_evolution.panel8.v1" *) module rt_facility_panel8(inout wire [7:0] front,back); endmodule
(* blackbox, rt_spec="configured.facility_evolution.fiber.v1" *) module rt_facility_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
(* rt_spec="configured.facility_evolution.compute_rack.v1" *)
module rt_facility_compute_rack #(parameter RACK_INDEX=0)(inout wire [3:0] p);
 wire [3:0] nic,front,ordered_front;
 rt_small_dc_decimal_permutation #(.FIRST(RACK_INDEX*4),.STEP(1),.COUNT(4)) order(
  .logical_ports(ordered_front),.physical_ports(front));
 rt_facility_panel4 pp1(.front(front),.back(p));
 genvar c;
 generate for(c=0;c<4;c=c+1) begin:computes
  rt_facility_computer computer(.p(nic[c]));
  rt_facility_fiber patch(.a(nic[c]),.b(ordered_front[c]));
 end endgenerate
endmodule
// Composition bound to spec `configured.facility_evolution.leaf_rack.v1` instantiating
// rt_facility_fiber, rt_facility_leaf, rt_facility_panel8,
// rt_small_dc_decimal_permutation. Ports: inout [7:0] down; inout up. Parameters:
// LEAF_INDEX=0.
(* rt_spec="configured.facility_evolution.leaf_rack.v1" *)
module rt_facility_leaf_rack #(parameter LEAF_INDEX=0)(inout wire [7:0] down,up);
 wire [15:0] ports; wire [7:0] front,ordered_front;
 // Match the original global endpoint lexical panel allocation.
 rt_small_dc_decimal_permutation #(.FIRST(LEAF_INDEX),.STEP(4),.COUNT(8)) order(
  .logical_ports(ordered_front),.physical_ports(front));
 rt_facility_leaf leaf(.p(ports));
 rt_facility_panel8 pp1(.front(front),.back(down));
 assign up=ports[15:8];
 genvar i;
 generate for(i=0;i<8;i=i+1) begin:patches
  rt_facility_fiber patch(.a(ordered_front[i]),.b(ports[i]));
 end endgenerate
endmodule
// Composition bound to spec `configured.facility_evolution.spine_rack.v1` instantiating
// rt_facility_spine. Ports: inout [31:0] p.
(* rt_spec="configured.facility_evolution.spine_rack.v1" *)
module rt_facility_spine_rack(inout wire [31:0] p); rt_facility_spine spine(.p(p)); endmodule
// Composition bound to spec `configured.facility_evolution.row.v1` instantiating
// rt_facility_compute_rack. Ports: inout [31:0] p.
(* rt_spec="configured.facility_evolution.row.v1" *)
module rt_facility_compute_row(inout wire [31:0] p);
 genvar r; generate for(r=0;r<8;r=r+1) begin:racks
  rt_facility_compute_rack #(.RACK_INDEX(r)) rack(.p(p[r*4+:4]));
 end endgenerate
endmodule
// Composition bound to spec `configured.facility_evolution.row.v1` instantiating
// rt_facility_leaf_rack. Ports: inout [31:0] down; inout up.
(* rt_spec="configured.facility_evolution.row.v1" *)
module rt_facility_leaf_row(inout wire [31:0] down,up);
 genvar r; generate for(r=0;r<4;r=r+1) begin:racks
  rt_facility_leaf_rack #(.LEAF_INDEX(r)) rack(.down(down[r*8+:8]),.up(up[r*8+:8]));
 end endgenerate
endmodule
// Composition bound to spec `configured.facility_evolution.row.v1` instantiating
// rt_facility_spine_rack. Ports: inout [31:0] p.
(* rt_spec="configured.facility_evolution.row.v1" *)
module rt_facility_spine_row(inout wire [31:0] p); rt_facility_spine_rack rack(.p(p)); endmodule
// Composition bound to spec `configured.facility_evolution.hall.v1` instantiating
// rt_facility_compute_row, rt_facility_fiber, rt_facility_leaf_row,
// rt_facility_spine_row, rt_small_dc_decimal_permutation. Ports: none.
(* rt_spec="configured.facility_evolution.hall.v1" *)
module rt_facility_hall;
 wire [31:0] computes,ordered_computes,down,ordered_down,up,spine;
 rt_facility_compute_row ROW_0(.p(computes));
 rt_facility_leaf_row LEAF_ROW(.down(down),.up(up));
 rt_facility_spine_row SPINE_ROW(.p(spine));
 genvar r,l,k,p;
 generate for(p=0;p<4;p=p+1) begin:panel_order
  rt_small_dc_decimal_permutation #(.FIRST(p),.STEP(4),.COUNT(8)) order(
   .logical_ports(ordered_down[p*8+:8]),.physical_ports(down[p*8+:8]));
 end endgenerate
 generate for(r=0;r<8;r=r+1) begin:source_racks
  rt_small_dc_decimal_permutation #(.FIRST(r*4),.STEP(1),.COUNT(4)) order(
   .logical_ports(ordered_computes[r*4+:4]),.physical_ports(computes[r*4+:4]));
  for(l=0;l<4;l=l+1) begin:leaf_trunks
   rt_facility_fiber #(.LENGTH_MM(3000)) trunk(.a(ordered_computes[r*4+l]),.b(ordered_down[l*8+r]));
  end
 end
 for(k=0;k<32;k=k+1) begin:uplinks
  rt_facility_fiber #(.LENGTH_MM(6000)) cable(.a(up[k]),.b(spine[k]));
 end endgenerate
endmodule
// Composition bound to spec `configured.facility_evolution.datacenter.v1` instantiating
// rt_facility_hall. Ports: none.
(* rt_spec="configured.facility_evolution.datacenter.v1" *)
module rt_facility_datacenter; rt_facility_hall HALL(); endmodule
