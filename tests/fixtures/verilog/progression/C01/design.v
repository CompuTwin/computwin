// Native transcription of the independently authored synthetic progression.
(* blackbox, rt_spec="progression.computer" *) module computer(inout wire [0:0] p);

endmodule
(* blackbox, rt_spec="progression.leaf" *) module leaf(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.spine" *) module spine(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.source_patch" *) module source_patch(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.tier" *) module tier(inout wire [0:0] a, b);

endmodule
(* rt_spec="progression.compute_rack" *) module compute_rack(inout wire [3:0] p);
 wire [0:0] n0;
 computer node0(.p(n0));
 assign p[0 +: 1] = n0;
 wire [0:0] n1;
 computer node1(.p(n1));
 assign p[1 +: 1] = n1;
 wire [0:0] n2;
 computer node2(.p(n2));
 assign p[2 +: 1] = n2;
 wire [0:0] n3;
 computer node3(.p(n3));
 assign p[3 +: 1] = n3;

endmodule
(* rt_spec="progression.leaf_rack" *) module leaf_rack(inout wire [15:0] p);
 wire [15:0] s;
 leaf sw(.p(s));
 assign p[7:0] = s[7:0];
 assign p[15:8] = s[15:8];

endmodule
(* rt_spec="progression.spine_rack" *) module spine_rack(inout wire [7:0] p);
 wire [15:0] s;
 spine sw(.p(s));
 assign p = s[7:0];
endmodule
(* rt_spec="progression.plane0" *) module leaf_plane0(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane0" *) module spine_plane0(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.row" *) module compute_row(inout wire [7:0] p);
 compute_rack COMPUTE_RACK0(.p(p[0 +: 4]));
 compute_rack COMPUTE_RACK1(.p(p[4 +: 4]));
endmodule
(* rt_spec="progression.row" *) module leaf_row0(inout wire [15:0] p);
 leaf_plane0 PLANE0(.p(p[0 +: 16]));
endmodule
(* rt_spec="progression.row" *) module spine_row(inout wire [7:0] p);
 spine_plane0 PLANE0(.p(p[0 +: 8]));
endmodule
(* rt_spec="progression.hall" *) module progression_hall;
 wire [7:0] c, s, plane_order;
 wire [15:0] l;
 compute_row COMPUTE_ROW(.p(c));
 spine_row SPINE_ROW(.p(s));
 rt_full_bipartite_ports #(.LEFT(8), .RIGHT(1)) endpoint_mapping(.left(c), .right(plane_order));
 leaf_row0 LEAF_ROW0(.p(l[0 +: 16]));
 source_patch endpoint_0_0(.a(plane_order[0]), .b(l[0]));
 tier tier_0_0(.a(l[8]), .b(s[0]));
 source_patch endpoint_1_0(.a(plane_order[1]), .b(l[1]));
 tier tier_0_1(.a(l[9]), .b(s[1]));
 source_patch endpoint_2_0(.a(plane_order[2]), .b(l[2]));
 tier tier_0_2(.a(l[10]), .b(s[2]));
 source_patch endpoint_3_0(.a(plane_order[3]), .b(l[3]));
 tier tier_0_3(.a(l[11]), .b(s[3]));
 source_patch endpoint_4_0(.a(plane_order[4]), .b(l[4]));
 tier tier_0_4(.a(l[12]), .b(s[4]));
 source_patch endpoint_5_0(.a(plane_order[5]), .b(l[5]));
 tier tier_0_5(.a(l[13]), .b(s[5]));
 source_patch endpoint_6_0(.a(plane_order[6]), .b(l[6]));
 tier tier_0_6(.a(l[14]), .b(s[6]));
 source_patch endpoint_7_0(.a(plane_order[7]), .b(l[7]));
 tier tier_0_7(.a(l[15]), .b(s[7]));
endmodule
(* rt_spec="progression.datacenter" *) module progression_datacenter; progression_hall HALL(); endmodule
module design; progression_datacenter DC(); endmodule
