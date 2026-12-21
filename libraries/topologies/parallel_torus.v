// Three wrapped dimensions. X varies fastest. One edge per positive step.
// Inside a machine, the actual transport need not be a field-replaceable cable.
module rt_parallel_torus #(parameter X=4, Y=4, Z=4)(inout wire [6*X*Y*Z-1:0] ports);
    localparam EDGES=3*X*Y*Z;
    wire [EDGES-1:0] a, b;
    rt_torus_lattice_ports #(.DIMS(3), .D0(X), .D1(Y), .D2(Z), .WRAP(7)) lattice(
        .ports(ports), .a(a), .b(b));
    genvar e;
    generate for (e=0; e<EDGES; e=e+1) begin: edges
        rt_parallel_adjacency step(.a(a[e]), .b(b[e]));
    end endgenerate
endmodule
