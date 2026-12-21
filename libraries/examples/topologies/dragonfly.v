// Family: topologies/dragonfly.v
// Supported dimensions: GROUPS >= 2, ROUTERS >= 1 and
// 1 <= LINKS_PER_PAIR <= ROUTERS. GLOBAL_PORTS_PER_ROUTER >= 1 and
// PORTS_PER_ROUTER >= (ROUTERS-1)+GLOBAL_PORTS_PER_ROUTER. LOCAL_LENGTH_MM and
// GLOBAL_LENGTH_MM are positive. Anything else elaborates
// rt_error_invalid_dragonfly_dimensions_ports_or_length. A router assigned more
// global links than GLOBAL_PORTS_PER_ROUTER elaborates
// rt_error_dragonfly_router_global_capacity. The port vector has
// GROUPS*ROUTERS*PORTS_PER_ROUTER bits.
module rt_example_topologies_dragonfly;
    wire [7:0] ports;
    rt_dragonfly_links #(.GROUPS(2), .ROUTERS(2), .LINKS_PER_PAIR(1), .GLOBAL_PORTS_PER_ROUTER(1),
        .PORTS_PER_ROUTER(2), .LOCAL_LENGTH_MM(2000), .GLOBAL_LENGTH_MM(20000)) fabric(.ports(ports));
endmodule
