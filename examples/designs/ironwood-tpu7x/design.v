// A sub-cube has open boundaries. A complete cube closes all three axes.
// Host tiles use a configured 2x2x1 layout. X varies fastest within each tile.
module design #(parameter X=4, Y=4, Z=4);
    localparam CUBE=(X==4 && Y==4 && Z==4);
    localparam VALID=CUBE || (X==2 && Y==4 && Z==4) ||
        (X==2 && Y==2 && (Z==1 || Z==2 || Z==4));
    localparam N=X*Y*Z;
    localparam D=Z==1 ? 2 : 3;
    localparam EDGES=CUBE ? 3*N : 3*N-Y*Z-X*Z-X*Y;
    wire [N*2*D-1:0] axes;
    wire [EDGES-1:0] a,b;
    genvar h,i,e;
    generate
        if (!VALID) begin: invalid
            rt_error_select_supported_ironwood_slice bad();
        end
        for (h=0; h<N/4; h=h+1) begin: hosts
            for (i=0; i<4; i=i+1) begin: chips
                localparam CHIP=2*(h%(X/2))+i%2 + X*(2*((h/(X/2))%(Y/2))+i/2)
                    + X*Y*(h/(X*Y/4));
                wire inject;
                wire [5:0] neighbor;
                tpu7x_chip node(.p(inject));
                rt_parallel_site fabric(.endpoint(inject), .neighbor(neighbor));
                assign axes[CHIP*2*D+:2*D]=neighbor[0+:2*D];
            end
        end
        for (e=0; e<EDGES; e=e+1) begin: edges
            // In the cube only, e/N is the dimension and e%N the source chip.
            if (CUBE && ((e%N)/(1<<(2*(e/N))))%4==3) begin: wrap
                ironwood_ocs_path step(.a(a[e]), .b(b[e]));
            end else begin: direct
                ironwood_direct step(.a(a[e]), .b(b[e]));
            end
        end
    endgenerate
    rt_torus_lattice_ports #(.DIMS(D), .D0(X), .D1(Y), .D2(Z), .WRAP(CUBE ? 7 : 0))
        ici(.ports(axes), .a(a), .b(b));
endmodule

// One network endpoint per physical chip, two separately addressable memories.
(* rt_spec="tpu7x.chip.v1" *)
module tpu7x_chip(inout wire p);
    genvar c;
    generate for (c=0; c<2; c=c+1) begin: chiplets
        tpu_tensor tensor();
        tpu_sparse sparse0(), sparse1();
        tpu_hbm hbm();
    end endgenerate
endmodule

(* blackbox, rt_spec="tpu7x.tensor.v1" *) module tpu_tensor; endmodule
(* blackbox, rt_spec="tpu7x.sparse.v1" *) module tpu_sparse; endmodule
(* blackbox, rt_spec="tpu7x.hbm.v1" *) module tpu_hbm; endmodule
(* blackbox, rt_spec="tpu7x.ocs_path.v1" *) module ironwood_ocs_path(inout wire a,b); endmodule
(* blackbox, rt_spec="tpu7x.direct.v1" *) module ironwood_direct(inout wire a,b); endmodule
