// Configured original Dragonfly inventory. Spare cages are explicit capacity.
(* blackbox, rt_spec="configured.dragonfly.computer.v1" *)
module rt_source_df_computer(inout wire p); endmodule

// Black-box leaf cell bound to spec `configured.dragonfly.router.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.dragonfly.router.v1" *)
module rt_source_df_router(inout wire [31:0] p); endmodule

// Composition bound to spec `configured.dragonfly.computer_rack.v1` instantiating
// rt_source_df_computer. Ports: inout [7:0] p.
(* rt_spec="configured.dragonfly.computer_rack.v1" *)
module rt_source_df_computer_rack(inout wire [7:0] p);
 genvar n; generate for(n=0;n<8;n=n+1) begin:nodes
  rt_source_df_computer node(.p(p[n]));
 end endgenerate
endmodule

// Composition bound to spec `configured.dragonfly.router_rack.v1` instantiating
// rt_source_df_router. Ports: inout [31:0] p.
(* rt_spec="configured.dragonfly.router_rack.v1" *)
module rt_source_df_router_rack(inout wire [31:0] p);
 rt_source_df_router group(.p(p));
endmodule

// Source-authored optical cable facts do not establish electrical lane count.
(* blackbox, rt_spec="configured.dragonfly.fiber.v1" *)
module rt_source_df_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
