// One IBM Blue Gene/L midplane. Configure the link chips to close all three axes.
// Index n=32*board+2*card+chip is a study ordering, not IBM's physical pinout.
module design;
    wire [3071:0] ports;
    genvar b, c, i;
    generate
        for (b=0; b<16; b=b+1) begin: boards
            for (c=0; c<16; c=c+1) begin: cards
                for (i=0; i<2; i=i+1) begin: chips
                    wire inject;
                    bgl_node node(.p(inject));
                    rt_parallel_site fabric(.endpoint(inject), .neighbor(ports[(32*b+2*c+i)*6+:6]));
                end
            end
        end
    endgenerate
    rt_parallel_torus #(.X(8), .Y(8), .Z(8)) torus(.ports(ports));
endmodule

(* rt_spec="bgl.node.v1" *)
module bgl_node(inout wire p);
    bgl_asic chip();
    bgl_memory dram();
endmodule

(* blackbox, rt_spec="bgl.powerpc440.v1" *) module bgl_asic; endmodule
(* blackbox, rt_spec="bgl.dram.v1" *) module bgl_memory; endmodule
