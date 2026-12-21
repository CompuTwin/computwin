// One compute NIC reaches one switch port through patch, trunk and patch cables over two passive panels.
(* blackbox, rt_spec="spr.computer.v1" *) module spr_computer(inout wire p); endmodule
(* blackbox, rt_spec="spr.switch.v1" *) module spr_switch(inout wire p); endmodule
(* blackbox, rt_spec="spr.panel.v1" *) module spr_panel(inout wire front, back); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module spr_patch(inout wire a, b); endmodule
(* blackbox, rt_spec="spr.trunk.v1" *) module spr_trunk(inout wire a, b); endmodule
(* rt_spec="spr.src_rack.v1" *) module spr_src_rack(inout wire p);
    wire n, f;
    spr_computer node(.p(n));
    spr_panel pp(.front(f), .back(p));
    spr_patch patch(.a(n), .b(f));
endmodule
(* rt_spec="spr.dst_rack.v1" *) module spr_dst_rack(inout wire p);
    wire s, b;
    spr_switch leaf(.p(s));
    spr_panel pp(.front(p), .back(b));
    spr_patch patch(.a(b), .b(s));
endmodule
module design;
    wire t, u;
    spr_src_rack SRC(.p(t));
    spr_dst_rack DST(.p(u));
    spr_trunk trunk(.a(t), .b(u));
endmodule
