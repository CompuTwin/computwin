// Project-selected physical bindings; the shared 100G devices library is absent.
(* blackbox, rt_spec="cm2-sketch.router.v1" *)
module cm2_sketch_router(inout wire [13:0] p); endmodule

(* blackbox, rt_spec="cm2-sketch.endpoint.v1" *)
module cm2_sketch_endpoint(inout wire uplink); endmodule

(* blackbox, rt_spec="cm2-sketch.fiber.v1" *)
module rt_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule
