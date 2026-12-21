// Configured parts of the lane-level two-stage shuffle fabric; no vendor identity claimed.
(* blackbox, rt_spec="lane-shuffle.computer.v1" *)
module ls_computer(inout wire nic); endmodule
// Two link-granular 400G downlinks and two lane-granular uplink faces of 4 x 100G.
(* blackbox, rt_spec="lane-shuffle.leaf.v1" *)
module ls_leaf(inout wire [1:0] down, inout wire [7:0] up); endmodule
// One chassis device with PORTS single-lane 100G ports.
(* blackbox, rt_spec="lane-shuffle.spine.v1" *)
module ls_spine #(parameter PORTS=1)(inout wire [PORTS-1:0] p); endmodule
// One 400G link (computer to leaf).
(* blackbox, rt_spec="lane-shuffle.fiber.v1" *)
module ls_fiber #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule
// MPO12 with 4 lanes per end (patch and trunk).
(* blackbox, rt_spec="lane-shuffle.lane-cable.v1" *)
module ls_lane_cable #(parameter LENGTH_MM=3000)(inout wire [3:0] a,b); endmodule
// One single-lane duplex 100G cable.
(* blackbox, rt_spec="lane-shuffle.duplex.v1" *)
module ls_duplex #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule
// End-of-row shuffle part: lane y of front face i leaves on back face (i+y) mod 4, position i.
(* blackbox, rt_spec="lane-shuffle.shuffle.v1" *)
module ls_shuffle(inout wire [15:0] front,back); endmodule
// Spine-hall breakout cassette: one 4-lane front face, four single-lane back positions.
(* blackbox, rt_spec="lane-shuffle.cassette.v1" *)
module ls_cassette(inout wire [3:0] front, inout wire [3:0] back); endmodule
