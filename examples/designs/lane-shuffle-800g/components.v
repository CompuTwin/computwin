// Configured parts of the 800G lane-level shuffle fabric; no vendor identity claimed.
(* blackbox, rt_spec="lane-shuffle-800g.computer.v1" *)
module ls8_computer(inout wire nic); endmodule
// Two link-granular 800G downlinks (one MPO-16 face each) and two lane-granular uplink faces of 8 x 100G.
(* blackbox, rt_spec="lane-shuffle-800g.leaf.v1" *)
module ls8_leaf(inout wire [1:0] down, inout wire [15:0] up); endmodule
// One chassis device with one lane-granular 800G port of eight 100G lanes on one MPO-16 face.
(* blackbox, rt_spec="lane-shuffle-800g.spine.v1" *)
module ls8_spine(inout wire [7:0] p); endmodule
// One whole 800G link (computer to leaf).
(* blackbox, rt_spec="lane-shuffle-800g.fiber.v1" *)
module ls8_fiber #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule
// MPO-16 with 8 lanes per end (patch and trunk).
(* blackbox, rt_spec="lane-shuffle-800g.lane-cable.v1" *)
module ls8_lane_cable #(parameter LENGTH_MM=3000)(inout wire [7:0] a,b); endmodule
// End-of-row shuffle part: lane y of front face i leaves on back face (i+y) mod 8, position i.
(* blackbox, rt_spec="lane-shuffle-800g.shuffle.v1" *)
module ls8_shuffle(inout wire [63:0] front,back); endmodule
// Spine-hall patch frame: eight straight-through MPO-16 adapters, trunk position = spine.
(* blackbox, rt_spec="lane-shuffle-800g.frame.v1" *)
module ls8_frame(inout wire [63:0] front,back); endmodule
