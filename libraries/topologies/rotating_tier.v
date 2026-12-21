// Conventional structural port mapping for round-robin tier striping.
// The caller places physical cable instances between its source devices and
// source_side; this module only maps each attachment to a destination port.
module rt_rotating_tier_ports #(
    parameter SOURCES=1, DESTINATIONS=1, LINKS_PER_SOURCE=1,
    parameter PORTS_PER_DESTINATION=1
)(inout wire [SOURCES*LINKS_PER_SOURCE-1:0] source_side,
  inout wire [DESTINATIONS*PORTS_PER_DESTINATION-1:0] destination_side);
    function integer destination_port;
        input integer source_index, link_index;
        integer s,d,remaining_sources,remaining_links;
        begin
            d=(source_index+link_index)%DESTINATIONS;
            // Every full cycle of source ordinals contributes LINKS_PER_SOURCE
            // arrivals to each destination. Count whole link cycles for the
            // remaining sources, then just their residual arrivals. Earlier
            // links of this source contribute link_index/DESTINATIONS.
            remaining_sources=source_index%DESTINATIONS;
            remaining_links=LINKS_PER_SOURCE%DESTINATIONS;
            destination_port=(source_index/DESTINATIONS)*LINKS_PER_SOURCE
                +remaining_sources*(LINKS_PER_SOURCE/DESTINATIONS)
                +link_index/DESTINATIONS;
            for(s=0;s<remaining_sources;s=s+1)
                if((d-s+DESTINATIONS)%DESTINATIONS<remaining_links)
                    destination_port=destination_port+1;
        end
    endfunction
    genvar s,k;
    generate
        if(SOURCES<1 || DESTINATIONS<1 || LINKS_PER_SOURCE<1 || PORTS_PER_DESTINATION<1) begin:invalid
            rt_error_invalid_rotating_tier_dimensions fail();
        end else begin:valid
            for(s=0;s<SOURCES;s=s+1) begin:sources
                for(k=0;k<LINKS_PER_SOURCE;k=k+1) begin:links
                    if(destination_port(s,k)>=PORTS_PER_DESTINATION) begin:overflow
                        rt_error_rotating_tier_port_capacity fail();
                    end else begin:connected
                        assign source_side[s*LINKS_PER_SOURCE+k] =
                            destination_side[((s+k)%DESTINATIONS)*PORTS_PER_DESTINATION+destination_port(s,k)];
                    end
                end
            end
        end
    endgenerate
endmodule
