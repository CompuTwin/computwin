// Illustrative hardware; explicit physical facts live in specifications/illustrative.json.
(* blackbox, rt_spec = "illustrative.server.v1" *)
module rt_server(inout wire uplink); endmodule

// Black-box leaf cell bound to spec `illustrative.leaf16.v1`. Ports: inout [15:0] p.
(* blackbox, rt_spec = "illustrative.leaf16.v1" *)
module rt_leaf16(inout wire [15:0] p); endmodule

// Black-box leaf cell bound to spec `illustrative.spine16.v1`. Ports: inout [15:0] p.
(* blackbox, rt_spec = "illustrative.spine16.v1" *)
module rt_spine16(inout wire [15:0] p); endmodule

// Black-box leaf cell bound to spec `illustrative.fiber.v1`. Ports: inout a; inout b.
// Parameters: LENGTH_MM=0.
(* blackbox, rt_spec = "illustrative.fiber.v1" *)
module rt_fiber #(parameter LENGTH_MM = 0)(inout wire a, b); endmodule
