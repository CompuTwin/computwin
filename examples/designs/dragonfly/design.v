// Representative four-group Dragonfly with an explicit 16-port product.
// Global and endpoint attachment budgets are authored per router.
module design #(
    parameter GROUPS=4, ROUTERS=4, LINKS_PER_PAIR=1,
    GLOBAL_PORTS_PER_ROUTER=1, ENDPOINTS_PER_GROUP=32,
    ENDPOINT_PORTS_PER_ROUTER=8
);
    localparam NETWORK_PORTS=ROUTERS-1+GLOBAL_PORTS_PER_ROUTER;
    wire [GROUPS*ROUTERS*NETWORK_PORTS-1:0] network;
    genvar g,r,e;
    generate
        if (NETWORK_PORTS+ENDPOINT_PORTS_PER_ROUTER>16) begin : invalid_device_capacity
            rt_error_dragonfly_exceeds_selected_device_ports fail();
        end
        for (g=0; g<GROUPS; g=g+1) begin : groups
            wire [ROUTERS*ENDPOINT_PORTS_PER_ROUTER-1:0] router_down;
            wire [ENDPOINTS_PER_GROUP-1:0] endpoint_up;
            for (r=0; r<ROUTERS; r=r+1) begin : routers
                wire [15:0] p;
                rt_leaf16 router(.p(p));
                assign network[(g*ROUTERS+r)*NETWORK_PORTS+:NETWORK_PORTS]=p[0+:NETWORK_PORTS];
                assign router_down[r*ENDPOINT_PORTS_PER_ROUTER+:ENDPOINT_PORTS_PER_ROUTER]=
                    p[NETWORK_PORTS+:ENDPOINT_PORTS_PER_ROUTER];
            end
            for (e=0; e<ENDPOINTS_PER_GROUP; e=e+1) begin : endpoints
                rt_server server(.uplink(endpoint_up[e]));
            end
            rt_local_endpoint_links #(.NODES(ROUTERS),.ENDPOINTS(ENDPOINTS_PER_GROUP),
                .NICS_PER_ENDPOINT(1),.PORTS_PER_NODE(ENDPOINT_PORTS_PER_ROUTER),.LENGTH_MM(2000))
                attachments(.endpoint_ports(endpoint_up),.node_ports(router_down));
        end
    endgenerate
    rt_dragonfly_links #(.GROUPS(GROUPS),.ROUTERS(ROUTERS),.LINKS_PER_PAIR(LINKS_PER_PAIR),
        .GLOBAL_PORTS_PER_ROUTER(GLOBAL_PORTS_PER_ROUTER),.PORTS_PER_ROUTER(NETWORK_PORTS),
        .LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(10000)) topology(.ports(network));
endmodule
