// Full local mesh plus explicit inter-group links. Global participants follow
// the existing corpus policy: router=((group_a+group_b)*LINKS_PER_PAIR+link)%ROUTERS.
// Reserve local ports [0,ROUTERS-2], then GLOBAL_PORTS_PER_ROUTER global ports.
// PORTS_PER_ROUTER is the caller-provided attachment bank, not a device fact.
module rt_dragonfly_links #(
    parameter GROUPS=0, ROUTERS=0, LINKS_PER_PAIR=0,
    GLOBAL_PORTS_PER_ROUTER=0, PORTS_PER_ROUTER=0,
    LOCAL_LENGTH_MM=0, GLOBAL_LENGTH_MM=0
)(inout wire [GROUPS*ROUTERS*PORTS_PER_ROUTER-1:0] ports);
    localparam LOCAL_PORTS=ROUTERS-1;

    // Count earlier peer-group links on this specific router. This prevents
    // two group pairs from occupying the same physical global port.
    function integer global_slot;
        input integer group_index, before_peer, router_index;
        integer peer, link;
        begin
            global_slot=0;
            for (peer=0; peer<before_peer; peer=peer+1)
                if (peer != group_index)
                    for (link=0; link<LINKS_PER_PAIR; link=link+1)
                        if (((group_index+peer)*LINKS_PER_PAIR+link)%ROUTERS == router_index)
                            global_slot=global_slot+1;
        end
    endfunction

    genvar g,a,b,r,l;
    generate
        if (GROUPS<2 || ROUTERS<1 || LINKS_PER_PAIR<1 || LINKS_PER_PAIR>ROUTERS ||
            GLOBAL_PORTS_PER_ROUTER<1 || PORTS_PER_ROUTER<LOCAL_PORTS+GLOBAL_PORTS_PER_ROUTER ||
            LOCAL_LENGTH_MM<=0 || GLOBAL_LENGTH_MM<=0) begin : invalid
            rt_error_invalid_dragonfly_dimensions_ports_or_length fail();
        end else begin : valid
            for (g=0; g<GROUPS; g=g+1) begin : groups
                for (r=0; r<ROUTERS; r=r+1) begin : router_capacity
                    if (global_slot(g,GROUPS,r)>GLOBAL_PORTS_PER_ROUTER) begin : invalid
                        rt_error_dragonfly_router_global_capacity #(
                            .REQUIRED_PORTS(global_slot(g,GROUPS,r)),
                            .AVAILABLE_PORTS(GLOBAL_PORTS_PER_ROUTER)) fail();
                    end
                end
                for (a=0; a<ROUTERS; a=a+1) begin : local_sources
                    for (b=a+1; b<ROUTERS; b=b+1) begin : local_destinations
                        rt_fiber #(.LENGTH_MM(LOCAL_LENGTH_MM)) cable(
                            .a(ports[(g*ROUTERS+a)*PORTS_PER_ROUTER+b-1]),
                            .b(ports[(g*ROUTERS+b)*PORTS_PER_ROUTER+a]));
                    end
                end
            end
            for (a=0; a<GROUPS; a=a+1) begin : source_groups
                for (b=a+1; b<GROUPS; b=b+1) begin : destination_groups
                    for (l=0; l<LINKS_PER_PAIR; l=l+1) begin : links
                        localparam ROUTER=((a+b)*LINKS_PER_PAIR+l)%ROUTERS;
                        rt_fiber #(.LENGTH_MM(GLOBAL_LENGTH_MM)) cable(
                            .a(ports[(a*ROUTERS+ROUTER)*PORTS_PER_ROUTER+LOCAL_PORTS+global_slot(a,b,ROUTER)]),
                            .b(ports[(b*ROUTERS+ROUTER)*PORTS_PER_ROUTER+LOCAL_PORTS+global_slot(b,a,ROUTER)]));
                    end
                end
            end
        end
    endgenerate
endmodule
