// Compact 64-PE partition of the Cray T3E topology. Keep X, Y and Z distinct:
// the 2,048-PE layout described by Scott and Thorson has the long axis on Y.
module design #(parameter X=4, Y=4, Z=4);
    wire [6*X*Y*Z-1:0] ports;
    genvar n;
    generate for (n=0; n<X*Y*Z; n=n+1) begin: pe
        wire inject;
        t3e_node node(.p(inject));
        rt_parallel_site fabric(.endpoint(inject), .neighbor(ports[6*n+:6]));
    end endgenerate
    rt_parallel_torus #(.X(X), .Y(Y), .Z(Z)) torus(.ports(ports));
endmodule

(* rt_spec="t3e.pe.v1" *)
module t3e_node(inout wire p);
    t3e_alpha cpu();
    t3e_memory dram();
endmodule
(* blackbox, rt_spec="t3e.alpha21164.v1" *) module t3e_alpha; endmodule
(* blackbox, rt_spec="t3e.memory.v1" *) module t3e_memory; endmodule
