// Board pads fixture (RT-ARCH-812): the pad-level board shape of esp32_cube connection-cube/model/pcbmodel.py,
// reduced to five parts. A QFN with an exposed pad, two caps, a resistor and a mounting hole.
// One instance per part (reference designator); N_<net> joins a net's pads, each through its
// copper c_<ref>__<pad>. Net names are encoded in N_ names: characters outside [A-Za-z0-9_] are __HH.
module design;
  bp_board board();
endmodule

(* rt_spec="bp.board.v1" *)
module bp_board();
  // parts
  wire U1__p1, U1__p2, U1__p3, U1__p4, U1__p5, U1__pEP;
  bp_fp_qfn_8_1ep_3x3mm_p0_5mm U1(.p1(U1__p1), .p2(U1__p2), .p3(U1__p3), .p4(U1__p4), .p5(U1__p5), .pEP(U1__pEP));
  wire C1__p1, C1__p2;
  bp_fp_c_0402_1005metric C1(.p1(C1__p1), .p2(C1__p2));
  wire C2__p1, C2__p2;
  bp_fp_c_0402_1005metric C2(.p1(C2__p1), .p2(C2__p2));
  wire R1__p1, R1__p2;
  bp_fp_r_0402_1005metric R1(.p1(R1__p1), .p2(R1__p2));
  bp_fp_mountinghole_2_2mm_m2 H1();
  // nets
  wire [3:0] N_GND__t;
  bp_net4 N_GND(.t(N_GND__t));
  bp_copper c_U1__5(.a(U1__p5), .b(N_GND__t[0]));
  bp_copper c_U1__EP(.a(U1__pEP), .b(N_GND__t[1]));
  bp_copper c_C1__2(.a(C1__p2), .b(N_GND__t[2]));
  bp_copper c_C2__2(.a(C2__p2), .b(N_GND__t[3]));
  wire [2:0] N_SIG__t;
  bp_net3 N_SIG(.t(N_SIG__t));
  bp_copper c_U1__2(.a(U1__p2), .b(N_SIG__t[0]));
  bp_copper c_C2__1(.a(C2__p1), .b(N_SIG__t[1]));
  bp_copper c_R1__2(.a(R1__p2), .b(N_SIG__t[2]));
  wire [2:0] N_VCC__t;
  bp_net3 N_VCC(.t(N_VCC__t));
  bp_copper c_U1__1(.a(U1__p1), .b(N_VCC__t[0]));
  bp_copper c_C1__1(.a(C1__p1), .b(N_VCC__t[1]));
  bp_copper c_R1__1(.a(R1__p1), .b(N_VCC__t[2]));
endmodule

(* blackbox, rt_spec="bp.fp.c_0402_1005metric.v1" *)
module bp_fp_c_0402_1005metric(inout wire p1, p2); endmodule
(* blackbox, rt_spec="bp.fp.mountinghole_2_2mm_m2.v1" *)
module bp_fp_mountinghole_2_2mm_m2(); endmodule
(* blackbox, rt_spec="bp.fp.qfn_8_1ep_3x3mm_p0_5mm.v1" *)
module bp_fp_qfn_8_1ep_3x3mm_p0_5mm(inout wire p1, p2, p3, p4, p5, pEP); endmodule
(* blackbox, rt_spec="bp.fp.r_0402_1005metric.v1" *)
module bp_fp_r_0402_1005metric(inout wire p1, p2); endmodule
(* blackbox, rt_spec="bp.net3.v1" *)
module bp_net3(inout wire [2:0] t); endmodule
(* blackbox, rt_spec="bp.net4.v1" *)
module bp_net4(inout wire [3:0] t); endmodule
(* blackbox, rt_spec="bp.copper.v1" *)
module bp_copper(inout wire a, b); endmodule
