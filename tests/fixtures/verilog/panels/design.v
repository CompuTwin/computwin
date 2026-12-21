(* blackbox, rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
(* blackbox, rt_spec="fixture.panel.v1" *) module panel(inout wire [2:0] front,back); endmodule
(* blackbox, rt_spec="fixture.panel-plain.v1" *) module panel_plain(inout wire [2:0] front,back); endmodule
(* rt_spec="fixture.rack.v1" *) module rack;
wire [2:0] left_ports,right_ports,af,ab,bf,bb;
panel panel_a(.front(af),.back(ab));
panel_plain panel_b(.front(bf),.back(bb));
genvar i;
generate for(i=0;i<3;i=i+1) begin: pairs
 server left(.uplink(left_ports[i])); server right(.uplink(right_ports[i]));
 fiber patch_a(.a(left_ports[i]),.b(af[i]));
 fiber trunk(.a(ab[i]),.b(bf[i]));
 fiber patch_b(.a(bb[i]),.b(right_ports[i]));
end endgenerate
endmodule
module design; rack rack(); endmodule
