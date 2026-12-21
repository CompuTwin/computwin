// Source dimensions [4,4]; the wiring is verified against the torus formula in verilog_ref_torus.rs.
(* blackbox, rt_spec="fixture.ref_torus.leaf" *)
module leaf(inout wire [15:0] p); endmodule
(* blackbox, rt_spec="fixture.ref_torus.computer" *)
module computer(inout wire p); endmodule
(* blackbox, rt_spec="fixture.ref_torus.fiber" *)
module fiber #(parameter LENGTH_MM=2000)(inout wire a,b); endmodule
(* rt_spec="fixture.ref_torus.compute_rack" *)
module compute_rack(inout wire p); computer node0(.p(p)); endmodule
(* rt_spec="fixture.ref_torus.switch_rack" *)
module switch_rack(inout wire [15:0] p); leaf torus_sw(.p(p)); endmodule
(* rt_spec="fixture.ref_torus.row" *)
module row(inout wire [15:0] attachments);
 genvar x;
 generate for(x=0;x<4;x=x+1) begin: nodes
   wire [15:0] p;
   wire nic;
   switch_rack SWITCH_RACK_0(.p(p));
   compute_rack RACK_0(.p(nic));
   fiber #(.LENGTH_MM(1000)) patch(.a(nic),.b(p[0]));
   assign attachments[x*4+:4]=p[15:12];
 end endgenerate
endmodule
(* rt_spec="fixture.ref_torus.hall" *)
module hall;
 wire [63:0] attachments;
 wire [31:0] a,b;
 genvar y,k;
 generate for(y=0;y<4;y=y+1) begin: rows
  row row(.attachments(attachments[y*16+:16]));
 end endgenerate
 rt_torus_lattice_ports #(.DIMS(2),.D0(4),.D1(4),.WRAP(3))
  topology(.ports(attachments),.a(a),.b(b));
 generate for(k=0;k<32;k=k+1) begin: links
  fiber #(.LENGTH_MM(2000)) cable(.a(a[k]),.b(b[k]));
 end endgenerate
endmodule
(* rt_spec="fixture.ref_torus.datacenter" *)
module datacenter; hall HALL(); endmodule
module design; datacenter DC(); endmodule
