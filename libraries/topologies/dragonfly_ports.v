// Cable-independent Dragonfly pin pairing. Instantiate selected cables between
// a and b: local group meshes first, then global group pairs in lexical order.
// Port banks are supplied by the caller and do not declare purchased hardware.
module rt_dragonfly_ports #(
    parameter GROUPS=0, ROUTERS=0, LINKS_PER_PAIR=0,
    GLOBAL_PORTS_PER_ROUTER=0, PORTS_PER_ROUTER=0
)(inout wire [GROUPS*ROUTERS*PORTS_PER_ROUTER-1:0] ports,
  inout wire [GROUPS*ROUTERS*(ROUTERS-1)/2+GROUPS*(GROUPS-1)/2*LINKS_PER_PAIR-1:0] a,b);
    localparam LOCAL_PORTS=ROUTERS-1;
    localparam LOCAL_PAIRS=ROUTERS*(ROUTERS-1)/2;
    localparam LOCAL_LINKS=GROUPS*LOCAL_PAIRS;
    function integer global_slot;
        input integer group_index, before_peer, router_index;
        integer peer, link;
        begin
            global_slot=0;
            for(peer=0;peer<before_peer;peer=peer+1)
                if(peer!=group_index)
                    for(link=0;link<LINKS_PER_PAIR;link=link+1)
                        if(((group_index+peer)*LINKS_PER_PAIR+link)%ROUTERS==router_index)
                            global_slot=global_slot+1;
        end
    endfunction
    genvar g,s,d,r,l;
    generate
        if(GROUPS<2 || ROUTERS<1 || LINKS_PER_PAIR<1 || LINKS_PER_PAIR>ROUTERS ||
           GLOBAL_PORTS_PER_ROUTER<1 || PORTS_PER_ROUTER<LOCAL_PORTS+GLOBAL_PORTS_PER_ROUTER) begin:invalid
            rt_error_invalid_dragonfly_port_dimensions fail();
        end else begin:valid
            for(g=0;g<GROUPS;g=g+1) begin:groups
                for(r=0;r<ROUTERS;r=r+1) begin:router_capacity
                    if(global_slot(g,GROUPS,r)>GLOBAL_PORTS_PER_ROUTER) begin:invalid
                        rt_error_dragonfly_router_global_capacity fail();
                    end
                end
                for(s=0;s<ROUTERS;s=s+1) begin:sources
                    for(d=s+1;d<ROUTERS;d=d+1) begin:destinations
                        localparam INDEX=g*LOCAL_PAIRS+s*(2*ROUTERS-s-1)/2+d-s-1;
                        assign a[INDEX]=ports[(g*ROUTERS+s)*PORTS_PER_ROUTER+d-1];
                        assign b[INDEX]=ports[(g*ROUTERS+d)*PORTS_PER_ROUTER+s];
                    end
                end
            end
            for(s=0;s<GROUPS;s=s+1) begin:source_groups
                for(d=s+1;d<GROUPS;d=d+1) begin:destination_groups
                    for(l=0;l<LINKS_PER_PAIR;l=l+1) begin:links
                        localparam ROUTER=((s+d)*LINKS_PER_PAIR+l)%ROUTERS;
                        localparam INDEX=LOCAL_LINKS+(s*(2*GROUPS-s-1)/2+d-s-1)*LINKS_PER_PAIR+l;
                        assign a[INDEX]=ports[(s*ROUTERS+ROUTER)*PORTS_PER_ROUTER+LOCAL_PORTS+global_slot(s,d,ROUTER)];
                        assign b[INDEX]=ports[(d*ROUTERS+ROUTER)*PORTS_PER_ROUTER+LOCAL_PORTS+global_slot(d,s,ROUTER)];
                    end
                end
            end
        end
    endgenerate
endmodule
