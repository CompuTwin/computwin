// A 2 x 2 x 4 group of 12-node Tofu units. Model all six axes, not 12
// copies of a 3-D torus. A and C are *open* pairs. B is a ring of three.
// Logical axis order is X,Y,Z,A,B,C, with X varying fastest.
module design #(parameter X=2, Y=2, Z=4);
    localparam UNITS=X*Y*Z;
    localparam NODES=UNITS*12;
    wire [NODES*12-1:0] axes;
    wire [NODES*5-1:0] a,b;
    genvar n, e;
    generate
        for (n=0; n<NODES; n=n+1) begin: sites
            wire inject;
            wire [9:0] neighbor;
            a64fx_node node(.p(inject));
            rt_parallel_site #(.DEGREE(10)) fabric(.endpoint(inject), .neighbor(neighbor));
            // Only A+ at A=0 and A- at A=1 are live. Likewise for C.
            assign axes[n*12+:6]=neighbor[5:0];
            assign axes[n*12+6+((n/UNITS)%2)]=neighbor[6];
            assign axes[n*12+8+:2]=neighbor[8:7];
            assign axes[n*12+10+n/(6*UNITS)]=neighbor[9];
        end
        for (e=0; e<NODES*5; e=e+1) begin: edges
            rt_parallel_adjacency step(.a(a[e]), .b(b[e]));
        end
    endgenerate
    rt_torus_lattice_ports #(.DIMS(6), .D0(X), .D1(Y), .D2(Z),
        .D3(2), .D4(3), .D5(2), .WRAP(6'b010111)) tofu(.ports(axes), .a(a), .b(b));
endmodule

(* rt_spec="fugaku.node.v1" *)
module a64fx_node(inout wire p);
    a64fx_cpu cpu();
    a64fx_assistant assistant0(), assistant1();
    genvar i;
    generate for (i=0; i<6; i=i+1) begin: tni
        tofu_interface port();
    end endgenerate
endmodule
// Each core memory group has twelve application cores and a local HBM2 stack.
(* rt_spec="fugaku.a64fx.v1" *)
module a64fx_cpu;
    genvar i;
    for (i=0; i<4; i=i+1) begin: cmg
        a64fx_cpu_group cpus();
        a64fx_hbm hbm();
    end
endmodule

(* blackbox, rt_spec="fugaku.cpus.v1" *) module a64fx_cpu_group; endmodule
(* blackbox, rt_spec="fugaku.hbm2.v1" *) module a64fx_hbm; endmodule
(* blackbox, rt_spec="fugaku.tni.v1" *) module tofu_interface; endmodule
(* blackbox, rt_spec="fugaku.assistant.v1" *) module a64fx_assistant; endmodule
