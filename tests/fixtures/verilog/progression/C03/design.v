// Native transcription of the independently authored synthetic progression.
(* blackbox, rt_spec="progression.computer" *) module computer(inout wire [3:0] p);

endmodule
(* blackbox, rt_spec="progression.leaf" *) module leaf(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.spine" *) module spine(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.source_patch" *) module source_patch(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.tier" *) module tier(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.destination_drop" *) module destination_drop(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.trunk" *) module trunk(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.source_panel" *) module source_panel(inout wire [15:0] front, back);

endmodule
(* blackbox, rt_spec="progression.leaf_panel" *) module leaf_panel(inout wire [7:0] front, back);

endmodule
(* rt_spec="progression.compute_rack" *) module compute_rack(inout wire [15:0] p);
 wire [15:0] front;
 source_panel pp(.front(front), .back(p));
 wire [3:0] n0;
 computer node0(.p(n0));
 source_patch patch_0_0(.a(n0[0 +: 1]), .b(front[0 +: 1]));
 source_patch patch_0_1(.a(n0[1 +: 1]), .b(front[1 +: 1]));
 source_patch patch_0_2(.a(n0[2 +: 1]), .b(front[2 +: 1]));
 source_patch patch_0_3(.a(n0[3 +: 1]), .b(front[3 +: 1]));
 wire [3:0] n1;
 computer node1(.p(n1));
 source_patch patch_1_0(.a(n1[0 +: 1]), .b(front[4 +: 1]));
 source_patch patch_1_1(.a(n1[1 +: 1]), .b(front[5 +: 1]));
 source_patch patch_1_2(.a(n1[2 +: 1]), .b(front[6 +: 1]));
 source_patch patch_1_3(.a(n1[3 +: 1]), .b(front[7 +: 1]));
 wire [3:0] n2;
 computer node2(.p(n2));
 source_patch patch_2_0(.a(n2[0 +: 1]), .b(front[8 +: 1]));
 source_patch patch_2_1(.a(n2[1 +: 1]), .b(front[9 +: 1]));
 source_patch patch_2_2(.a(n2[2 +: 1]), .b(front[10 +: 1]));
 source_patch patch_2_3(.a(n2[3 +: 1]), .b(front[11 +: 1]));
 wire [3:0] n3;
 computer node3(.p(n3));
 source_patch patch_3_0(.a(n3[0 +: 1]), .b(front[12 +: 1]));
 source_patch patch_3_1(.a(n3[1 +: 1]), .b(front[13 +: 1]));
 source_patch patch_3_2(.a(n3[2 +: 1]), .b(front[14 +: 1]));
 source_patch patch_3_3(.a(n3[3 +: 1]), .b(front[15 +: 1]));

endmodule
(* rt_spec="progression.leaf_rack" *) module leaf_rack(inout wire [15:0] p);
 wire [15:0] s;
 leaf sw(.p(s));
 wire [7:0] front;
 leaf_panel pp(.front(front), .back(p[7:0]));
 destination_drop drop0(.a(front[0]), .b(s[0]));
 destination_drop drop1(.a(front[1]), .b(s[1]));
 destination_drop drop2(.a(front[2]), .b(s[2]));
 destination_drop drop3(.a(front[3]), .b(s[3]));
 destination_drop drop4(.a(front[4]), .b(s[4]));
 destination_drop drop5(.a(front[5]), .b(s[5]));
 destination_drop drop6(.a(front[6]), .b(s[6]));
 destination_drop drop7(.a(front[7]), .b(s[7]));
 assign p[15:8] = s[15:8];

endmodule
(* rt_spec="progression.spine_rack" *) module spine_rack(inout wire [7:0] p);
 wire [15:0] s;
 spine sw(.p(s));
 assign p = s[7:0];
endmodule
(* rt_spec="progression.plane0" *) module leaf_plane0(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane0" *) module spine_plane0(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane1" *) module leaf_plane1(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane1" *) module spine_plane1(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane2" *) module leaf_plane2(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane2" *) module spine_plane2(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane3" *) module leaf_plane3(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane3" *) module spine_plane3(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.row" *) module compute_row(inout wire [31:0] p);
 compute_rack COMPUTE_RACK0(.p(p[0 +: 16]));
 compute_rack COMPUTE_RACK1(.p(p[16 +: 16]));
endmodule
(* rt_spec="progression.row" *) module leaf_row0(inout wire [63:0] p);
 leaf_plane0 PLANE0(.p(p[0 +: 16]));
 leaf_plane1 PLANE1(.p(p[16 +: 16]));
 leaf_plane2 PLANE2(.p(p[32 +: 16]));
 leaf_plane3 PLANE3(.p(p[48 +: 16]));
endmodule
(* rt_spec="progression.row" *) module spine_row(inout wire [31:0] p);
 spine_plane0 PLANE0(.p(p[0 +: 8]));
 spine_plane1 PLANE1(.p(p[8 +: 8]));
 spine_plane2 PLANE2(.p(p[16 +: 8]));
 spine_plane3 PLANE3(.p(p[24 +: 8]));
endmodule
(* rt_spec="progression.hall" *) module progression_hall;
 wire [31:0] c, s, plane_order;
 wire [63:0] l;
 compute_row COMPUTE_ROW(.p(c));
 spine_row SPINE_ROW(.p(s));
 rt_full_bipartite_ports #(.LEFT(8), .RIGHT(4)) endpoint_mapping(.left(c), .right(plane_order));
 leaf_row0 LEAF_ROW0(.p(l[0 +: 64]));
 trunk endpoint_0_0(.a(plane_order[0]), .b(l[0]));
 tier tier_0_0(.a(l[8]), .b(s[0]));
 trunk endpoint_1_0(.a(plane_order[1]), .b(l[1]));
 tier tier_0_1(.a(l[9]), .b(s[1]));
 trunk endpoint_2_0(.a(plane_order[2]), .b(l[2]));
 tier tier_0_2(.a(l[10]), .b(s[2]));
 trunk endpoint_3_0(.a(plane_order[3]), .b(l[3]));
 tier tier_0_3(.a(l[11]), .b(s[3]));
 trunk endpoint_4_0(.a(plane_order[4]), .b(l[4]));
 tier tier_0_4(.a(l[12]), .b(s[4]));
 trunk endpoint_5_0(.a(plane_order[5]), .b(l[5]));
 tier tier_0_5(.a(l[13]), .b(s[5]));
 trunk endpoint_6_0(.a(plane_order[6]), .b(l[6]));
 tier tier_0_6(.a(l[14]), .b(s[6]));
 trunk endpoint_7_0(.a(plane_order[7]), .b(l[7]));
 tier tier_0_7(.a(l[15]), .b(s[7]));
 trunk endpoint_0_1(.a(plane_order[8]), .b(l[16]));
 tier tier_1_0(.a(l[24]), .b(s[8]));
 trunk endpoint_1_1(.a(plane_order[9]), .b(l[17]));
 tier tier_1_1(.a(l[25]), .b(s[9]));
 trunk endpoint_2_1(.a(plane_order[10]), .b(l[18]));
 tier tier_1_2(.a(l[26]), .b(s[10]));
 trunk endpoint_3_1(.a(plane_order[11]), .b(l[19]));
 tier tier_1_3(.a(l[27]), .b(s[11]));
 trunk endpoint_4_1(.a(plane_order[12]), .b(l[20]));
 tier tier_1_4(.a(l[28]), .b(s[12]));
 trunk endpoint_5_1(.a(plane_order[13]), .b(l[21]));
 tier tier_1_5(.a(l[29]), .b(s[13]));
 trunk endpoint_6_1(.a(plane_order[14]), .b(l[22]));
 tier tier_1_6(.a(l[30]), .b(s[14]));
 trunk endpoint_7_1(.a(plane_order[15]), .b(l[23]));
 tier tier_1_7(.a(l[31]), .b(s[15]));
 trunk endpoint_0_2(.a(plane_order[16]), .b(l[32]));
 tier tier_2_0(.a(l[40]), .b(s[16]));
 trunk endpoint_1_2(.a(plane_order[17]), .b(l[33]));
 tier tier_2_1(.a(l[41]), .b(s[17]));
 trunk endpoint_2_2(.a(plane_order[18]), .b(l[34]));
 tier tier_2_2(.a(l[42]), .b(s[18]));
 trunk endpoint_3_2(.a(plane_order[19]), .b(l[35]));
 tier tier_2_3(.a(l[43]), .b(s[19]));
 trunk endpoint_4_2(.a(plane_order[20]), .b(l[36]));
 tier tier_2_4(.a(l[44]), .b(s[20]));
 trunk endpoint_5_2(.a(plane_order[21]), .b(l[37]));
 tier tier_2_5(.a(l[45]), .b(s[21]));
 trunk endpoint_6_2(.a(plane_order[22]), .b(l[38]));
 tier tier_2_6(.a(l[46]), .b(s[22]));
 trunk endpoint_7_2(.a(plane_order[23]), .b(l[39]));
 tier tier_2_7(.a(l[47]), .b(s[23]));
 trunk endpoint_0_3(.a(plane_order[24]), .b(l[48]));
 tier tier_3_0(.a(l[56]), .b(s[24]));
 trunk endpoint_1_3(.a(plane_order[25]), .b(l[49]));
 tier tier_3_1(.a(l[57]), .b(s[25]));
 trunk endpoint_2_3(.a(plane_order[26]), .b(l[50]));
 tier tier_3_2(.a(l[58]), .b(s[26]));
 trunk endpoint_3_3(.a(plane_order[27]), .b(l[51]));
 tier tier_3_3(.a(l[59]), .b(s[27]));
 trunk endpoint_4_3(.a(plane_order[28]), .b(l[52]));
 tier tier_3_4(.a(l[60]), .b(s[28]));
 trunk endpoint_5_3(.a(plane_order[29]), .b(l[53]));
 tier tier_3_5(.a(l[61]), .b(s[29]));
 trunk endpoint_6_3(.a(plane_order[30]), .b(l[54]));
 tier tier_3_6(.a(l[62]), .b(s[30]));
 trunk endpoint_7_3(.a(plane_order[31]), .b(l[55]));
 tier tier_3_7(.a(l[63]), .b(s[31]));
endmodule
(* rt_spec="progression.datacenter" *) module progression_datacenter; progression_hall HALL(); endmodule
module design; progression_datacenter DC(); endmodule
