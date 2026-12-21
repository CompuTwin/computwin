// Cable-independent boolean-hypercube pin pairing. Node n supplies PORTS_PER_NODE
// attachments; dimension d of node n is attachment n*PORTS_PER_NODE+PORT_BASE+d.
// Each XOR-neighbor pair is emitted exactly once, from its zero-bit endpoint:
// link d*2^(DIMENSIONS-1)+c mates node n's dimension-d attachment (a) with the
// same attachment of n^(1<<d) (b), where c is n with bit d removed. The caller
// instantiates its own selected cable between a[i] and b[i] for every i.
//
// Only module-level parameters appear inside the generate loops; per-iteration
// localparams make the pinned elaborator superlinear at full machine scale.
module rt_hypercube_ports #(
    parameter DIMENSIONS=0, PORTS_PER_NODE=0, PORT_BASE=0
)(
    inout wire [((DIMENSIONS>=1 && DIMENSIONS<=30) ? (64'd1<<DIMENSIONS) : 1)*
                ((PORTS_PER_NODE>0) ? PORTS_PER_NODE : 1)-1:0] ports,
    inout wire [((DIMENSIONS>=1 && DIMENSIONS<=30) ?
                 DIMENSIONS*(64'd1<<(DIMENSIONS-1)) : 1)-1:0] a, b
);
    genvar node, dimension;
    generate
        if (DIMENSIONS<1 || DIMENSIONS>30) begin : invalid
            rt_error_invalid_hypercube_port_dimensions fail();
        end else if (PORT_BASE<0 || PORTS_PER_NODE<PORT_BASE+DIMENSIONS) begin : invalid_capacity
            rt_error_hypercube_port_window #(
                .REQUIRED_PORTS(PORT_BASE+DIMENSIONS),.AVAILABLE_PORTS(PORTS_PER_NODE)) fail();
        end else begin : valid
            for (dimension=0; dimension<DIMENSIONS; dimension=dimension+1) begin : dimensions
                for (node=0; node<(64'd1<<DIMENSIONS); node=node+1) begin : nodes
                    if ((node & (64'd1<<dimension))==0) begin : forward
                        assign a[dimension*(64'd1<<(DIMENSIONS-1))+
                                 (((node>>(dimension+1))<<dimension) | (node & ((64'd1<<dimension)-1)))]
                            = ports[node*PORTS_PER_NODE+PORT_BASE+dimension];
                        assign b[dimension*(64'd1<<(DIMENSIONS-1))+
                                 (((node>>(dimension+1))<<dimension) | (node & ((64'd1<<dimension)-1)))]
                            = ports[(node ^ (64'd1<<dimension))*PORTS_PER_NODE+PORT_BASE+dimension];
                    end
                end
            end
        end
    endgenerate
endmodule
