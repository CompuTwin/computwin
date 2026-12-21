(* blackbox, rt_spec="progression.nvlink_cable" *) module nvlink_cable(inout wire a,b); endmodule
// Native transcription of the independently authored synthetic progression.
(* rt_spec="progression.computer" *) module computer(inout wire [7:0] p, inout wire [7:0] nv);
 gpu gpu0(.nv(nv[0]));
 gpu gpu1(.nv(nv[1]));
 gpu gpu2(.nv(nv[2]));
 gpu gpu3(.nv(nv[3]));
 gpu gpu4(.nv(nv[4]));
 gpu gpu5(.nv(nv[5]));
 gpu gpu6(.nv(nv[6]));
 gpu gpu7(.nv(nv[7]));

endmodule
(* blackbox, rt_spec="progression.leaf" *) module leaf(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.spine" *) module spine(inout wire [15:0] p);

endmodule
(* blackbox, rt_spec="progression.gpu" *) module gpu(inout wire nv);

endmodule
(* blackbox, rt_spec="progression.nvswitch" *) module nvswitch(inout wire [31:0] p);

endmodule
(* blackbox, rt_spec="progression.source_patch" *) module source_patch(inout wire [3:0] a, b);

endmodule
(* blackbox, rt_spec="progression.tier" *) module tier(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.destination_drop" *) module destination_drop(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.trunk" *) module trunk(inout wire [0:0] a, b);

endmodule
(* blackbox, rt_spec="progression.source_panel" *) module source_panel(inout wire [31:0] front, back);

endmodule
(* blackbox, rt_spec="progression.leaf_panel" *) module leaf_panel(inout wire [7:0] front, back);

endmodule
(* rt_spec="progression.compute_rack" *) module compute_rack(inout wire [31:0] p);
 wire [31:0] front;
 source_panel pp(.front(front), .back(p));
 wire [31:0] nv;
 nvswitch nvs(.p(nv));
 wire [7:0] n0;
 computer node0(.p(n0), .nv(gpu_nv0));
 wire [7:0] gpu_nv0;
 nvlink_cable nv_0_0(.a(gpu_nv0[0]), .b(nv[0]));
 nvlink_cable nv_0_1(.a(gpu_nv0[1]), .b(nv[1]));
 nvlink_cable nv_0_2(.a(gpu_nv0[2]), .b(nv[2]));
 nvlink_cable nv_0_3(.a(gpu_nv0[3]), .b(nv[3]));
 nvlink_cable nv_0_4(.a(gpu_nv0[4]), .b(nv[4]));
 nvlink_cable nv_0_5(.a(gpu_nv0[5]), .b(nv[5]));
 nvlink_cable nv_0_6(.a(gpu_nv0[6]), .b(nv[6]));
 nvlink_cable nv_0_7(.a(gpu_nv0[7]), .b(nv[7]));
 source_patch patch_0_0(.a(n0[0 +: 4]), .b(front[0 +: 4]));
 source_patch patch_0_1(.a(n0[4 +: 4]), .b(front[4 +: 4]));
 wire [7:0] n1;
 computer node1(.p(n1), .nv(gpu_nv1));
 wire [7:0] gpu_nv1;
 nvlink_cable nv_1_0(.a(gpu_nv1[0]), .b(nv[8]));
 nvlink_cable nv_1_1(.a(gpu_nv1[1]), .b(nv[9]));
 nvlink_cable nv_1_2(.a(gpu_nv1[2]), .b(nv[10]));
 nvlink_cable nv_1_3(.a(gpu_nv1[3]), .b(nv[11]));
 nvlink_cable nv_1_4(.a(gpu_nv1[4]), .b(nv[12]));
 nvlink_cable nv_1_5(.a(gpu_nv1[5]), .b(nv[13]));
 nvlink_cable nv_1_6(.a(gpu_nv1[6]), .b(nv[14]));
 nvlink_cable nv_1_7(.a(gpu_nv1[7]), .b(nv[15]));
 source_patch patch_1_0(.a(n1[0 +: 4]), .b(front[8 +: 4]));
 source_patch patch_1_1(.a(n1[4 +: 4]), .b(front[12 +: 4]));
 wire [7:0] n2;
 computer node2(.p(n2), .nv(gpu_nv2));
 wire [7:0] gpu_nv2;
 nvlink_cable nv_2_0(.a(gpu_nv2[0]), .b(nv[16]));
 nvlink_cable nv_2_1(.a(gpu_nv2[1]), .b(nv[17]));
 nvlink_cable nv_2_2(.a(gpu_nv2[2]), .b(nv[18]));
 nvlink_cable nv_2_3(.a(gpu_nv2[3]), .b(nv[19]));
 nvlink_cable nv_2_4(.a(gpu_nv2[4]), .b(nv[20]));
 nvlink_cable nv_2_5(.a(gpu_nv2[5]), .b(nv[21]));
 nvlink_cable nv_2_6(.a(gpu_nv2[6]), .b(nv[22]));
 nvlink_cable nv_2_7(.a(gpu_nv2[7]), .b(nv[23]));
 source_patch patch_2_0(.a(n2[0 +: 4]), .b(front[16 +: 4]));
 source_patch patch_2_1(.a(n2[4 +: 4]), .b(front[20 +: 4]));
 wire [7:0] n3;
 computer node3(.p(n3), .nv(gpu_nv3));
 wire [7:0] gpu_nv3;
 nvlink_cable nv_3_0(.a(gpu_nv3[0]), .b(nv[24]));
 nvlink_cable nv_3_1(.a(gpu_nv3[1]), .b(nv[25]));
 nvlink_cable nv_3_2(.a(gpu_nv3[2]), .b(nv[26]));
 nvlink_cable nv_3_3(.a(gpu_nv3[3]), .b(nv[27]));
 nvlink_cable nv_3_4(.a(gpu_nv3[4]), .b(nv[28]));
 nvlink_cable nv_3_5(.a(gpu_nv3[5]), .b(nv[29]));
 nvlink_cable nv_3_6(.a(gpu_nv3[6]), .b(nv[30]));
 nvlink_cable nv_3_7(.a(gpu_nv3[7]), .b(nv[31]));
 source_patch patch_3_0(.a(n3[0 +: 4]), .b(front[24 +: 4]));
 source_patch patch_3_1(.a(n3[4 +: 4]), .b(front[28 +: 4]));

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
(* rt_spec="progression.plane4" *) module leaf_plane4(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane4" *) module spine_plane4(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane5" *) module leaf_plane5(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane5" *) module spine_plane5(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane6" *) module leaf_plane6(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane6" *) module spine_plane6(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.plane7" *) module leaf_plane7(inout wire [15:0] p); leaf_rack LEAF_RACK(.p(p)); endmodule
(* rt_spec="progression.plane7" *) module spine_plane7(inout wire [7:0] p); spine_rack SPINE_RACK(.p(p)); endmodule
(* rt_spec="progression.row" *) module compute_row(inout wire [63:0] p);
 compute_rack COMPUTE_RACK0(.p(p[0 +: 32]));
 compute_rack COMPUTE_RACK1(.p(p[32 +: 32]));
endmodule
(* rt_spec="progression.row" *) module leaf_row0(inout wire [63:0] p);
 leaf_plane0 PLANE0(.p(p[0 +: 16]));
 leaf_plane1 PLANE1(.p(p[16 +: 16]));
 leaf_plane2 PLANE2(.p(p[32 +: 16]));
 leaf_plane3 PLANE3(.p(p[48 +: 16]));
endmodule
(* rt_spec="progression.row" *) module leaf_row1(inout wire [63:0] p);
 leaf_plane4 PLANE4(.p(p[0 +: 16]));
 leaf_plane5 PLANE5(.p(p[16 +: 16]));
 leaf_plane6 PLANE6(.p(p[32 +: 16]));
 leaf_plane7 PLANE7(.p(p[48 +: 16]));
endmodule
(* rt_spec="progression.row" *) module spine_row(inout wire [63:0] p);
 spine_plane0 PLANE0(.p(p[0 +: 8]));
 spine_plane1 PLANE1(.p(p[8 +: 8]));
 spine_plane2 PLANE2(.p(p[16 +: 8]));
 spine_plane3 PLANE3(.p(p[24 +: 8]));
 spine_plane4 PLANE4(.p(p[32 +: 8]));
 spine_plane5 PLANE5(.p(p[40 +: 8]));
 spine_plane6 PLANE6(.p(p[48 +: 8]));
 spine_plane7 PLANE7(.p(p[56 +: 8]));
endmodule
(* rt_spec="progression.hall" *) module progression_hall;
 wire [63:0] c, s, plane_order;
 wire [127:0] l;
 compute_row COMPUTE_ROW(.p(c));
 spine_row SPINE_ROW(.p(s));
 rt_full_bipartite_ports #(.LEFT(8), .RIGHT(8)) endpoint_mapping(.left(c), .right(plane_order));
 leaf_row0 LEAF_ROW0(.p(l[0 +: 64]));
 leaf_row1 LEAF_ROW1(.p(l[64 +: 64]));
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
 trunk endpoint_0_4(.a(plane_order[32]), .b(l[64]));
 tier tier_4_0(.a(l[72]), .b(s[32]));
 trunk endpoint_1_4(.a(plane_order[33]), .b(l[65]));
 tier tier_4_1(.a(l[73]), .b(s[33]));
 trunk endpoint_2_4(.a(plane_order[34]), .b(l[66]));
 tier tier_4_2(.a(l[74]), .b(s[34]));
 trunk endpoint_3_4(.a(plane_order[35]), .b(l[67]));
 tier tier_4_3(.a(l[75]), .b(s[35]));
 trunk endpoint_4_4(.a(plane_order[36]), .b(l[68]));
 tier tier_4_4(.a(l[76]), .b(s[36]));
 trunk endpoint_5_4(.a(plane_order[37]), .b(l[69]));
 tier tier_4_5(.a(l[77]), .b(s[37]));
 trunk endpoint_6_4(.a(plane_order[38]), .b(l[70]));
 tier tier_4_6(.a(l[78]), .b(s[38]));
 trunk endpoint_7_4(.a(plane_order[39]), .b(l[71]));
 tier tier_4_7(.a(l[79]), .b(s[39]));
 trunk endpoint_0_5(.a(plane_order[40]), .b(l[80]));
 tier tier_5_0(.a(l[88]), .b(s[40]));
 trunk endpoint_1_5(.a(plane_order[41]), .b(l[81]));
 tier tier_5_1(.a(l[89]), .b(s[41]));
 trunk endpoint_2_5(.a(plane_order[42]), .b(l[82]));
 tier tier_5_2(.a(l[90]), .b(s[42]));
 trunk endpoint_3_5(.a(plane_order[43]), .b(l[83]));
 tier tier_5_3(.a(l[91]), .b(s[43]));
 trunk endpoint_4_5(.a(plane_order[44]), .b(l[84]));
 tier tier_5_4(.a(l[92]), .b(s[44]));
 trunk endpoint_5_5(.a(plane_order[45]), .b(l[85]));
 tier tier_5_5(.a(l[93]), .b(s[45]));
 trunk endpoint_6_5(.a(plane_order[46]), .b(l[86]));
 tier tier_5_6(.a(l[94]), .b(s[46]));
 trunk endpoint_7_5(.a(plane_order[47]), .b(l[87]));
 tier tier_5_7(.a(l[95]), .b(s[47]));
 trunk endpoint_0_6(.a(plane_order[48]), .b(l[96]));
 tier tier_6_0(.a(l[104]), .b(s[48]));
 trunk endpoint_1_6(.a(plane_order[49]), .b(l[97]));
 tier tier_6_1(.a(l[105]), .b(s[49]));
 trunk endpoint_2_6(.a(plane_order[50]), .b(l[98]));
 tier tier_6_2(.a(l[106]), .b(s[50]));
 trunk endpoint_3_6(.a(plane_order[51]), .b(l[99]));
 tier tier_6_3(.a(l[107]), .b(s[51]));
 trunk endpoint_4_6(.a(plane_order[52]), .b(l[100]));
 tier tier_6_4(.a(l[108]), .b(s[52]));
 trunk endpoint_5_6(.a(plane_order[53]), .b(l[101]));
 tier tier_6_5(.a(l[109]), .b(s[53]));
 trunk endpoint_6_6(.a(plane_order[54]), .b(l[102]));
 tier tier_6_6(.a(l[110]), .b(s[54]));
 trunk endpoint_7_6(.a(plane_order[55]), .b(l[103]));
 tier tier_6_7(.a(l[111]), .b(s[55]));
 trunk endpoint_0_7(.a(plane_order[56]), .b(l[112]));
 tier tier_7_0(.a(l[120]), .b(s[56]));
 trunk endpoint_1_7(.a(plane_order[57]), .b(l[113]));
 tier tier_7_1(.a(l[121]), .b(s[57]));
 trunk endpoint_2_7(.a(plane_order[58]), .b(l[114]));
 tier tier_7_2(.a(l[122]), .b(s[58]));
 trunk endpoint_3_7(.a(plane_order[59]), .b(l[115]));
 tier tier_7_3(.a(l[123]), .b(s[59]));
 trunk endpoint_4_7(.a(plane_order[60]), .b(l[116]));
 tier tier_7_4(.a(l[124]), .b(s[60]));
 trunk endpoint_5_7(.a(plane_order[61]), .b(l[117]));
 tier tier_7_5(.a(l[125]), .b(s[61]));
 trunk endpoint_6_7(.a(plane_order[62]), .b(l[118]));
 tier tier_7_6(.a(l[126]), .b(s[62]));
 trunk endpoint_7_7(.a(plane_order[63]), .b(l[119]));
 tier tier_7_7(.a(l[127]), .b(s[63]));
endmodule
(* rt_spec="progression.datacenter" *) module progression_datacenter; progression_hall HALL(); endmodule
module design; progression_datacenter DC(); endmodule
