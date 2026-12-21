// Expected-invalid original source. The LC/MPO12 contradiction is intentional.
(* blackbox, rt_spec="configured.air.computer.v1" *) module air_computer(inout wire p); endmodule
(* blackbox, rt_spec="configured.air.leaf.v1" *) module air_leaf(inout wire [55:0] p); endmodule
(* blackbox, rt_spec="configured.air.spine.v1" *) module air_spine(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="configured.air.panel_compute.v1" *) module air_panel_compute(inout wire [3:0] front,back); endmodule
(* blackbox, rt_spec="configured.air.panel_leaf.v1" *) module air_panel_leaf(inout wire [55:0] front,back); endmodule
(* blackbox, rt_spec="configured.air.panel_spine.v1" *) module air_panel_spine(inout wire [63:0] front,back); endmodule
(* blackbox, rt_spec="configured.air.panel_trunk12.v1" *) module air_panel_trunk12(inout wire [11:0] front,back); endmodule
(* blackbox, rt_spec="configured.air.panel_trunk6.v1" *) module air_panel_trunk6(inout wire [5:0] front,back); endmodule
(* blackbox, rt_spec="configured.air.lc.v1" *) module air_lc(inout wire a,b); endmodule
(* blackbox, rt_spec="configured.air.mpo.v1" *) module air_mpo(inout wire a,b); endmodule

(* rt_spec="configured.air.rack_compute.v1" *)
module air_compute_rack(inout wire p);
 wire [3:0] front,back;wire nic;assign p=back[0];
 air_panel_compute panel(.front(front),.back(back));air_computer node(.p(nic));
 air_lc patch(.a(nic),.b(front[0]));
endmodule
(* rt_spec="configured.air.rack_leaf.v1" *)
module air_leaf_rack #(parameter ROW=0)(inout wire [9:0] down,inout wire [15:0] up);
 wire [55:0] front,back;wire [111:0] ports;
 assign down=back[9:0];assign up=back[25:10];
 air_panel_leaf panel(.front(front),.back(back));
function integer before_decimal;
 input integer a,b; integer pa,pb,done,da,db;
 begin pa=1;pb=1;done=0;before_decimal=0;
  while(a/pa>=10)pa=pa*10; while(b/pb>=10)pb=pb*10;
  while(!done)begin da=(a/pa)%10;db=(b/pb)%10;
   if(da!=db)begin before_decimal=da<db;done=1;end
   else if(pa==1 || pb==1)begin before_decimal=(pa==1 && pb!=1);done=1;end
   else begin pa=pa/10;pb=pb/10;end
  end
 end
endfunction
function integer down_face;
 input integer computer,rack;integer j,value;
 begin down_face=0;for(j=0;j<10;j=j+1)begin
  value=2*rack+(j/2)*4+j%2;
  if(before_decimal(value,computer))down_face=down_face+1;
 end end
endfunction

 genvar l,k;
 for(l=0;l<2;l=l+1)begin:leaves
  air_leaf leaf(.p(ports[l*56+:56]));
  for(k=0;k<5;k=k+1)begin:downlinks
   air_lc patch(.a(ports[l*56+k]),.b(front[down_face(2*ROW+4*k+l,ROW)]));
  end
  for(k=0;k<8;k=k+1)begin:uplinks
   air_mpo patch(.a(ports[l*56+48+k]),.b(front[10+l*8+k]));
  end
 end
endmodule
(* rt_spec="configured.air.rack_spine.v1" *)
module air_spine_rack(inout wire [31:0] p);
 wire [63:0] front,back;wire [127:0] ports;assign p=back[31:0];
 air_panel_spine panel(.front(front),.back(back));
 genvar s,k;
 for(s=0;s<2;s=s+1)begin:spines air_spine spine(.p(ports[s*64+:64]));end
 for(k=0;k<32;k=k+1)begin:patches air_mpo patch(.a(front[k]),.b(ports[(k%2)*64+k/2]));end
endmodule
(* rt_spec="configured.air.rack_mmr.v1" *)
module air_mmr; wire [11:0] f,b;air_panel_trunk12 panel(.front(f),.back(b));endmodule
(* rt_spec="configured.air.rack_hda.v1" *)
module air_hda;
 wire [11:0] f,b;wire [5:0] f0,b0,f1,b1;
 air_panel_trunk12 mmr(.front(f),.back(b));
 air_panel_trunk6 row_1(.front(f0),.back(b0));air_panel_trunk6 row_2(.front(f1),.back(b1));
endmodule
(* rt_spec="configured.air.rack_eda.v1" *)
module air_eda;wire [5:0] f,b;air_panel_trunk6 panel(.front(f),.back(b));endmodule
(* rt_spec="configured.air.row.v1" *)
module air_row #(parameter ROW=0)(inout wire [9:0] computers,down,inout wire [15:0] up);
 genvar r;for(r=0;r<10;r=r+1)begin:racks air_compute_rack rack(.p(computers[r]));end
 air_leaf_rack #(.ROW(ROW)) leaf_rack(.down(down),.up(up));
endmodule
(* rt_spec="configured.air.row.v1" *)
module air_spine_row(inout wire [31:0] p);air_spine_rack rack(.p(p));endmodule
(* rt_spec="configured.air.dc.v1" *)
module air_datacenter;
 air_mmr MMR();air_hda HDA();air_eda EDA_ROW_1(),EDA_ROW_2();
 wire [19:0] computers,down;wire [31:0] up,spines;
function integer before_decimal;
 input integer a,b; integer pa,pb,done,da,db;
 begin pa=1;pb=1;done=0;before_decimal=0;
  while(a/pa>=10)pa=pa*10; while(b/pb>=10)pb=pb*10;
  while(!done)begin da=(a/pa)%10;db=(b/pb)%10;
   if(da!=db)begin before_decimal=da<db;done=1;end
   else if(pa==1 || pb==1)begin before_decimal=(pa==1 && pb!=1);done=1;end
   else begin pa=pa/10;pb=pb/10;end
  end
 end
endfunction
function integer down_face;
 input integer computer,rack;integer j,value;
 begin down_face=0;for(j=0;j<10;j=j+1)begin
  value=2*rack+(j/2)*4+j%2;
  if(before_decimal(value,computer))down_face=down_face+1;
 end end
endfunction

 genvar r,c,k;
 for(r=0;r<2;r=r+1)begin:rows
  air_row #(.ROW(r)) row(.computers(computers[r*10+:10]),.down(down[r*10+:10]),.up(up[r*16+:16]));
 end
 air_spine_row spine_row(.p(spines));
 // Original clos_planes is global, despite row-local prose: c%4 selects a leaf.
 for(c=0;c<20;c=c+1)begin:computer_trunks
  air_lc cable(.a(computers[c]),.b(down[((c%4)/2)*10+down_face(c,(c%4)/2)]));
 end
 for(k=0;k<32;k=k+1)begin:uplink_trunks air_mpo cable(.a(up[k]),.b(spines[k]));end
endmodule
module design;air_datacenter HALL();endmodule
