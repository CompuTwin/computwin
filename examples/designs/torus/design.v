// Each router uses p0 east, p1 west, p2 north, p3 south.
// The other twelve physical ports remain available for local attachments.
module design #(parameter X=3, Y=2);
    wire [X*Y*4-1:0] attachments;
    genvar r;
    generate
        for (r=0; r<X*Y; r=r+1) begin : routers
            wire [15:0] p;
            rt_leaf16 router(.p(p));
            assign attachments[r*4+:4] = p[3:0];
        end
    endgenerate
    rt_torus_links #(.X(X), .Y(Y), .LENGTH_MM(2000))
        topology(.ports(attachments));
endmodule
