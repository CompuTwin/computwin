
(* blackbox, rt_spec = "fixture.dual-nic-server.v1" *)
module dual_nic_server(inout wire [1:0] uplink); endmodule
(* rt_spec="fixture.rack.v1" *) module rack(inout wire a,b);
 wire [15:0] pa,pb; wire [1:0] u; assign a=pa[1]; assign b=pb[1];
 rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pb));
 dual_nic_server host(.uplink(u));
 rt_fiber #(.LENGTH_MM(1000)) up_a(.a(u[0]),.b(pa[0]));
 rt_fiber #(.LENGTH_MM(1000)) up_b(.a(u[1]),.b(pb[0]));
 rt_fiber #(.LENGTH_MM(1000)) cross(.a(pa[2]),.b(pb[2]));
endmodule
module network;
 wire a0,b0,a1,b1;
 rack rack_a(.a(a0),.b(b0)); rack rack_b(.a(a1),.b(b1));
 rt_fiber #(.LENGTH_MM(6000)) plane_zero(.a(a0),.b(a1));
 rt_fiber #(.LENGTH_MM(6000)) plane_one(.a(b0),.b(b1));
endmodule
module design; network net(); endmodule
