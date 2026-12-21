// Family: topologies/local_endpoints.v
// Supported dimensions: NODES, ENDPOINTS, NICS_PER_ENDPOINT, PORTS_PER_NODE
// and LENGTH_MM are positive, otherwise
// rt_error_invalid_local_endpoint_dimensions_or_length.
// ceil(ENDPOINTS/NODES)*NICS_PER_ENDPOINT <= PORTS_PER_NODE, otherwise
// rt_error_local_endpoint_router_capacity.
module rt_example_topologies_local_endpoints;
    wire [5:0] endpoint_ports;
    wire [7:0] node_ports;
    rt_local_endpoint_links #(.NODES(2), .ENDPOINTS(3), .NICS_PER_ENDPOINT(2),
        .PORTS_PER_NODE(4), .LENGTH_MM(3000)) placement(
        .endpoint_ports(endpoint_ports), .node_ports(node_ports));
endmodule
