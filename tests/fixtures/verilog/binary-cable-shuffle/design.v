// Illustrative fixed manufactured MPO8 part; whole-end attachment determines orientation.
(* blackbox, rt_spec = "fixture.binary_face.v1" *)
module face(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.binary_cycle.v1" *)
module cycle(inout wire [3:0] zeta, inout wire [3:0] alpha); endmodule
module design;
 wire [3:0] first_left, first_right, second_left, second_right;
 face left_first(.f0(first_left)); face right_first(.f0(first_right));
 face left_second(.f0(second_left)); face right_second(.f0(second_right));
 cycle z_first(.zeta(first_left), .alpha(first_right));
 cycle a_second(.alpha(second_left), .zeta(second_right));
endmodule
