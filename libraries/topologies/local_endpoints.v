// Explicit round-robin placement of whole computers onto local routers.
// Every NIC on endpoint e belongs to node e%NODES. Spare ports on other nodes
// cannot satisfy this node's demand. Caller binds these banks to real pinouts.
module rt_local_endpoint_links #(
    parameter NODES=0, ENDPOINTS=0, NICS_PER_ENDPOINT=0,
    PORTS_PER_NODE=0, LENGTH_MM=0
)(
    inout wire [ENDPOINTS*NICS_PER_ENDPOINT-1:0] endpoint_ports,
    inout wire [NODES*PORTS_PER_NODE-1:0] node_ports
);
    genvar endpoint,nic;
    generate
        if (NODES<=0 || ENDPOINTS<=0 || NICS_PER_ENDPOINT<=0 ||
            PORTS_PER_NODE<=0 || LENGTH_MM<=0) begin : invalid
            rt_error_invalid_local_endpoint_dimensions_or_length fail();
        end else if (((ENDPOINTS+NODES-1)/NODES)*NICS_PER_ENDPOINT>PORTS_PER_NODE) begin : invalid_capacity
            rt_error_local_endpoint_router_capacity #(
                .REQUIRED_PORTS(((ENDPOINTS+NODES-1)/NODES)*NICS_PER_ENDPOINT),
                .AVAILABLE_PORTS(PORTS_PER_NODE)) fail();
        end else begin : valid
            for (endpoint=0; endpoint<ENDPOINTS; endpoint=endpoint+1) begin : endpoints
                for (nic=0; nic<NICS_PER_ENDPOINT; nic=nic+1) begin : nics
                    rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                        .a(endpoint_ports[endpoint*NICS_PER_ENDPOINT+nic]),
                        .b(node_ports[(endpoint%NODES)*PORTS_PER_NODE+
                            (endpoint/NODES)*NICS_PER_ENDPOINT+nic]));
                end
            end
        end
    endgenerate
endmodule
