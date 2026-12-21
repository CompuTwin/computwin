// Family: topologies/torus_lattice.v
// Supported dimensions: 1 <= DIMS <= 6. Each used extent D0..D(DIMS-1) is at
// least 2, and unused extents stay 1. WRAP is a bit mask below 2^DIMS: a set bit
// closes that dimension into a ring. Anything else elaborates
// rt_error_invalid_torus_lattice_dimensions. ports has NODES*2*DIMS bits; a and
// b have one bit per link. The caller instantiates one cable between a[i] and
// b[i].
module rt_example_topologies_torus_lattice;
    wire [23:0] ports;
    wire [8:0] a, b;
    rt_torus_lattice_ports #(.DIMS(2), .D0(3), .D1(2), .WRAP(1)) lattice(.ports(ports), .a(a), .b(b));
    genvar i;
    for (i = 0; i < 9; i = i + 1) begin : links
        rt_fiber #(.LENGTH_MM(1000)) cable(.a(a[i]), .b(b[i]));
    end
endmodule
