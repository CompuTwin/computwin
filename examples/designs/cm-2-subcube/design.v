// One CM-2 router serves 16 bit-serial data processors. Keep the low DIMENSIONS
// address bits and fix the remaining bits. Set DIMENSIONS=12 for the full cube.
module design #(parameter DIMENSIONS=6);
    localparam CHIPS=(DIMENSIONS>=1 && DIMENSIONS<=12) ? (1<<DIMENSIONS) : 1;
    localparam EDGES=CHIPS*DIMENSIONS/2;
    wire [CHIPS*DIMENSIONS-1:0] ports;
    wire [EDGES-1:0] a,b;
    genvar i;
    generate
        if (DIMENSIONS<1 || DIMENSIONS>12) begin: invalid
            rt_error_cm2_requires_1_to_12_dimensions fail();
        end
        for (i=0; i<CHIPS; i=i+1) begin: chips
            wire inject;
            cm2_node node(.p(inject));
            rt_parallel_site #(.DEGREE(DIMENSIONS)) fabric(
                .endpoint(inject), .neighbor(ports[i*DIMENSIONS+:DIMENSIONS]));
        end
        for (i=0; i<EDGES; i=i+1) begin: edges
            rt_parallel_adjacency step(.a(a[i]), .b(b[i]));
        end
    endgenerate
    rt_hypercube_ports #(.DIMENSIONS(DIMENSIONS), .PORTS_PER_NODE(DIMENSIONS)) cube(
        .ports(ports), .a(a), .b(b));
endmodule

(* rt_spec="cm2.node.v1" *)
module cm2_node(inout wire p);
    genvar i;
    generate for (i=0; i<16; i=i+1) begin: processors
        cm2_bit_processor pe();
    end endgenerate
endmodule
(* blackbox, rt_spec="cm2.data_processor.v1" *) module cm2_bit_processor; endmodule
