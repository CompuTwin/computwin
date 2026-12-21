// One physical attachment per dimension, indexed node*PORTS_PER_NODE+dimension.
// Each XOR-neighbor pair is emitted exactly once, from its zero-bit endpoint.
// The caller selects rt_fiber's physical specification through its library roots.
module rt_hypercube_links #(
    parameter DIMENSIONS=0, PORTS_PER_NODE=0, LENGTH_MM=0
)(
    // Bound invalid dimensions before computing a vector shift, so malformed
    // input reaches the named guard rather than creating a huge negative range.
    inout wire [((DIMENSIONS>=1 && DIMENSIONS<=30) ? (64'd1<<DIMENSIONS) : 1)*
                ((PORTS_PER_NODE>0) ? PORTS_PER_NODE : 1)-1:0] ports
);
    genvar node,dimension;
    generate
        if (DIMENSIONS<1 || DIMENSIONS>30 || LENGTH_MM<=0) begin : invalid
            rt_error_invalid_hypercube_dimensions_or_length fail();
        end else if (PORTS_PER_NODE<DIMENSIONS) begin : invalid_capacity
            rt_error_hypercube_ports_per_node #(
                .REQUIRED_PORTS(DIMENSIONS),.AVAILABLE_PORTS(PORTS_PER_NODE)) fail();
        end else begin : valid
            for (node=0; node<(64'd1<<DIMENSIONS); node=node+1) begin : nodes
                for (dimension=0; dimension<DIMENSIONS; dimension=dimension+1) begin : dimensions
                    if ((node & (64'd1<<dimension))==0) begin : forward
                        rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                            .a(ports[node*PORTS_PER_NODE+dimension]),
                            .b(ports[(node ^ (64'd1<<dimension))*PORTS_PER_NODE+dimension]));
                    end
                end
            end
        end
    endgenerate
endmodule
