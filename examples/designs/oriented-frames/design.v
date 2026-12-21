// 32 pods on the 32 faces of a buckyball, each a rack of a computer, a leaf switch and the cable
// between them, and a core rack of one switch with a trunk to every pod. The shell places the pod
// 32 times: every placement is one frame (a position and orientation axes) in the constraints, so
// the pod is one block type however it is turned. This is the geometry of RT-ARCH-820 stage a;
// the radial trunks and the sphere's cabling are stage d.
(* rt_spec="oriented.rack.v1" *)
module od_pod(inout wire up);
    wire n, d;
    od_computer node(.p(n));
    od_leaf leaf(.down(d), .up(up));
    od_link link(.a(n), .b(d));
endmodule

(* rt_spec="oriented.rack.v1" *)
module od_core(inout wire [31:0] p);
    od_hub hub(.p(p));
endmodule

module od_shell;
    wire [31:0] up, ports;
    od_core core(.p(ports));
    genvar f;
    generate
        for (f = 0; f < 32; f = f + 1) begin: faces
            od_pod pod(.up(up[f]));
            od_trunk trunk(.a(up[f]), .b(ports[f]));
        end
    endgenerate
endmodule

module design;
    od_shell shell();
endmodule
