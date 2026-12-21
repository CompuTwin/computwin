// Equal source/destination populations, each with PORTS attachments. Source i
// starts its destination round robin at i. Per-destination slots preserve source
// order; this handles PORTS not divisible by OWNERS without dropping a link.
module rt_rotated_balanced_links #(parameter OWNERS=1, PORTS=64, LENGTH_MM=6000)(
    inout wire [OWNERS*PORTS-1:0] source_ports,
    inout wire [OWNERS*PORTS-1:0] destination_ports
);
    function integer destination_slot;
        input integer source_owner, local_slot;
        integer destination, prior, used;
        begin
            destination = (source_owner + local_slot) % OWNERS;
            used = source_owner * (PORTS / OWNERS);
            for (prior=0; prior<source_owner; prior=prior+1)
                if (((destination-prior+OWNERS)%OWNERS) < (PORTS%OWNERS)) used=used+1;
            destination_slot = used + local_slot / OWNERS;
        end
    endfunction
    genvar owner, port;
    generate
        if (OWNERS<=0 || PORTS<=0 || LENGTH_MM<=0) begin: invalid
            rt_error_positive_explicit_parameters_required fail();
        end else begin: valid
            for(owner=0; owner<OWNERS; owner=owner+1) begin: owners
                for(port=0; port<PORTS; port=port+1) begin: ports
                    rt_fiber #(.LENGTH_MM(LENGTH_MM)) cable(
                        .a(source_ports[owner*PORTS+port]),
                        .b(destination_ports[((owner+port)%OWNERS)*PORTS+destination_slot(owner,port)]));
                end
            end
        end
    endgenerate
endmodule
