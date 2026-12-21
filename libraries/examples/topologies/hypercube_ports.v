// Family: topologies/hypercube_ports.v
// Supported dimensions: 1 <= DIMENSIONS <= 30, otherwise
// rt_error_invalid_hypercube_port_dimensions. PORT_BASE >= 0 and
// PORTS_PER_NODE >= PORT_BASE+DIMENSIONS, otherwise
// rt_error_hypercube_port_window. ports has 2^DIMENSIONS*PORTS_PER_NODE bits;
// a and b have DIMENSIONS*2^(DIMENSIONS-1) bits each. The caller instantiates
// one cable between a[i] and b[i].
module rt_example_topologies_hypercube_ports;
    wire [11:0] ports;
    wire [3:0] a, b;
    rt_hypercube_ports #(.DIMENSIONS(2), .PORTS_PER_NODE(3), .PORT_BASE(1)) pairing(
        .ports(ports), .a(a), .b(b));
    genvar i;
    for (i = 0; i < 4; i = i + 1) begin : links
        rt_fiber #(.LENGTH_MM(1000)) cable(.a(a[i]), .b(b[i]));
    end
endmodule
