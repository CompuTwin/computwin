// Source rack: one four-port switch and a panel. Destination rack: two two-NIC computes and a panel.
// Chain i: switch port i -> source panel -> trunk -> destination panel -> compute i/2 nic i%2.
(* blackbox, rt_spec="pr.computer.v1" *) module pr_computer(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="pr.switch.v1" *) module pr_switch(inout wire [3:0] p); endmodule
(* blackbox, rt_spec="pr.panel.v1" *) module pr_panel(inout wire [3:0] front, back); endmodule
(* blackbox, rt_spec="pr.patch.v1" *) module pr_patch(inout wire a, b); endmodule
(* blackbox, rt_spec="pr.trunk.v1" *) module pr_trunk(inout wire a, b); endmodule
(* rt_spec="pr.src_rack.v1" *) module pr_src_rack(inout wire [3:0] p);
    wire [3:0] s, f;
    pr_switch sw(.p(s));
    pr_panel pp1(.front(f), .back(p));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: patches
        pr_patch patch(.a(s[i]), .b(f[i]));
    end endgenerate
endmodule
(* rt_spec="pr.dst_rack.v1" *) module pr_dst_rack(inout wire [3:0] p);
    wire [3:0] b;
    wire [1:0] n0, n1;
    pr_computer node0(.p(n0));
    pr_computer node1(.p(n1));
    pr_panel pp1(.front(p), .back(b));
    pr_patch patch0(.a(b[0]), .b(n0[0]));
    pr_patch patch1(.a(b[1]), .b(n0[1]));
    pr_patch patch2(.a(b[2]), .b(n1[0]));
    pr_patch patch3(.a(b[3]), .b(n1[1]));
endmodule
(* rt_spec="pr.row.v1" *) module pr_row(inout wire [3:0] t, u);
    pr_src_rack SRC_RACK(.p(t));
    pr_dst_rack DST_RACK(.p(u));
endmodule
(* rt_spec="pr.hall.v1" *) module pr_hall;
    wire [3:0] t, u;
    pr_row ROW_0(.t(t), .u(u));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: trunks
        pr_trunk trunk(.a(t[i]), .b(u[i]));
    end endgenerate
endmodule
(* rt_spec="pr.dc.v1" *) module pr_dc;
    pr_hall HALL();
endmodule
module design;
    pr_dc DC();
endmodule
