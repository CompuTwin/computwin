// Four-dimensional cube: sixteen routers, thirty-two physical cables.
module design #(parameter DIMENSIONS=4);
    localparam NODES=(DIMENSIONS>=1 && DIMENSIONS<=16) ? (64'd1<<DIMENSIONS) : 1;
    wire [NODES*DIMENSIONS-1:0] attachments;
    genvar n;
    generate
        if (DIMENSIONS>16) begin : invalid_device_capacity
            rt_error_hypercube_exceeds_selected_device_ports fail();
        end
        for (n=0; n<NODES; n=n+1) begin : nodes
            wire [15:0] p;
            rt_leaf16 router(.p(p));
            assign attachments[n*DIMENSIONS+:DIMENSIONS]=p[0+:DIMENSIONS];
        end
    endgenerate
    rt_hypercube_links #(.DIMENSIONS(DIMENSIONS),.PORTS_PER_NODE(DIMENSIONS),.LENGTH_MM(2000))
        topology(.ports(attachments));
endmodule
