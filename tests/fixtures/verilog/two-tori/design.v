// Two disconnected 3x2 router-only tori in one design.
module design #(parameter X=3, Y=2);
    wire [X*Y*4-1:0] a_att;
    wire [X*Y*4-1:0] b_att;
    genvar r;
    generate
        for (r=0; r<X*Y; r=r+1) begin : a_routers
            wire [15:0] p;
            rt_leaf16 router(.p(p));
            assign a_att[r*4+:4] = p[3:0];
        end
        for (r=0; r<X*Y; r=r+1) begin : b_routers
            wire [15:0] p;
            rt_leaf16 router(.p(p));
            assign b_att[r*4+:4] = p[3:0];
        end
    endgenerate
    rt_torus_links #(.X(X), .Y(Y), .LENGTH_MM(2000)) a_topology(.ports(a_att));
    rt_torus_links #(.X(X), .Y(Y), .LENGTH_MM(2000)) b_topology(.ports(b_att));
endmodule
