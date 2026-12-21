// Family: topologies/dragonfly_ports.v
// Supported dimensions: as topologies/dragonfly.v without lengths:
// GROUPS >= 2, ROUTERS >= 1, 1 <= LINKS_PER_PAIR <= ROUTERS,
// GLOBAL_PORTS_PER_ROUTER >= 1 and PORTS_PER_ROUTER >=
// (ROUTERS-1)+GLOBAL_PORTS_PER_ROUTER, otherwise
// rt_error_invalid_dragonfly_port_dimensions. A router capacity overflow
// elaborates rt_error_dragonfly_router_global_capacity. a and b have
// GROUPS*ROUTERS*(ROUTERS-1)/2 + GROUPS*(GROUPS-1)/2*LINKS_PER_PAIR bits.
// The caller instantiates one cable between a[i] and b[i].
module rt_example_topologies_dragonfly_ports;
    wire [7:0] ports;
    wire [2:0] a, b;
    rt_dragonfly_ports #(.GROUPS(2), .ROUTERS(2), .LINKS_PER_PAIR(1), .GLOBAL_PORTS_PER_ROUTER(1),
        .PORTS_PER_ROUTER(2)) pairing(.ports(ports), .a(a), .b(b));
    genvar i;
    for (i = 0; i < 3; i = i + 1) begin : links
        rt_fiber #(.LENGTH_MM(2000)) cable(.a(a[i]), .b(b[i]));
    end
endmodule
