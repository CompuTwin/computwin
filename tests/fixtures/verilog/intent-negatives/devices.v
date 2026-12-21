(* blackbox, rt_spec="configured.negative.server.v1" *)
module negative_server(inout wire p); endmodule
(* blackbox, rt_spec=PORTS==32 ? "configured.negative.leaf32.v1" : "configured.negative.leaf48.v1" *)
module negative_leaf #(parameter PORTS=32)(inout wire [PORTS-1:0] p); endmodule
(* blackbox, rt_spec=PORTS==8 ? "configured.negative.spine8.v1" : PORTS==32 ? "configured.negative.spine32.v1" : PORTS==64 ? "configured.negative.spine64.v1" : "configured.negative.spine192.v1" *)
module negative_spine #(parameter PORTS=64)(inout wire [PORTS-1:0] p); endmodule
(* blackbox, rt_spec="configured.negative.fiber.v1" *)
module negative_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule
