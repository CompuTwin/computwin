// Configured CM-2-style corpus sketch; this is not a historical hardware BOM.
// Preserve 14-port routers, one single-NIC endpoint per node and explicit
// 1G optical duplex-LC links. Processor/RAM internals remain unspecified.
module design #(parameter DIMENSIONS=12);
    localparam NODES=(DIMENSIONS>=1 && DIMENSIONS<=13) ? (64'd1<<DIMENSIONS) : 1;
    localparam ENDPOINT_PORTS=14-DIMENSIONS;
    wire [NODES*DIMENSIONS-1:0] attachments;
    genvar n;
    generate
        if (DIMENSIONS<1 || DIMENSIONS>13) begin : invalid_device_capacity
            rt_error_cm2_sketch_requires_one_endpoint_port fail();
        end
        for (n=0; n<NODES; n=n+1) begin : nodes
            wire [13:0] p;
            wire endpoint_up;
            cm2_sketch_router router(.p(p));
            cm2_sketch_endpoint endpoint(.uplink(endpoint_up));
            rt_fiber #(.LENGTH_MM(1000)) endpoint_cable(.a(endpoint_up),.b(p[0]));
            assign attachments[n*DIMENSIONS+:DIMENSIONS]=p[ENDPOINT_PORTS+:DIMENSIONS];
        end
    endgenerate
    rt_hypercube_links #(.DIMENSIONS(DIMENSIONS),.PORTS_PER_NODE(DIMENSIONS),.LENGTH_MM(2000))
        topology(.ports(attachments));
endmodule
