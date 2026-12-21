// Configured parts of the striped row; no vendor identity claimed. Every face is a 4-lane 800G-class
// OSFP face (two faces per cage); bit f*4+y of a port is lane y of face f.
// A node: NICS 800G NICs, NIC k = faces 2k (breakout 0) and 2k+1 (breakout 1), each NIC one cage
// with an installed optic. The specification generates exactly NICS cages, so no NIC is left
// unconnected.
(* blackbox, rt_spec="striped-row.computer.v1" *)
module sr_computer #(parameter NICS=1)(inout wire [NICS*8-1:0] p); endmodule
// A leaf switch: DOWN_FACES down faces then UP_FACES up faces, two to a cage in that order (so the
// last down face and the first up face share a cage when DOWN_FACES is odd), single plane.
(* blackbox, rt_spec="striped-row.leaf.v1" *)
module sr_leaf #(parameter DOWN_FACES=3, UP_FACES=3)(inout wire [DOWN_FACES*4-1:0] down, inout wire [UP_FACES*4-1:0] up); endmodule
// A spine switch: PORTS cages of two faces each.
(* blackbox, rt_spec="striped-row.spine.v1" *)
module sr_spine #(parameter PORTS=1)(inout wire [PORTS*8-1:0] p); endmodule
// One 4-lane cable, MPO12 type A single-mode (patch cord, trunk connector cable, row-end trunk).
(* blackbox, rt_spec="striped-row.lane-cable.v1" *)
module sr_lane_cable #(parameter LENGTH_MM=3000)(inout wire [3:0] a,b); endmodule
// The 4 x 4 lane shuffle part: lane y of front face i leaves on back face (i+y) mod 4, position i.
(* blackbox, rt_spec="striped-row.shuffle.v1" *)
module sr_shuffle(inout wire [15:0] front,back); endmodule
// The row-end shuffle part: 2 front and 2 back faces; lane y of front face i leaves on back face
// (i+y) mod 2 at position 2i + y div 2 (mapping [0,4,1,5,6,2,7,3]).
(* blackbox, rt_spec="striped-row.shuffle-2x2.v1" *)
module sr_shuffle2(inout wire [7:0] front,back); endmodule
// Spine patch frame: two 4-lane positions, one mated pair (an adapter), face f to face f.
(* blackbox, rt_spec="striped-row.frame.v1" *)
module sr_frame(inout wire [7:0] front,back); endmodule
