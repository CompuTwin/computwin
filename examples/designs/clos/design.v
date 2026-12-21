// Three-tier folded Clos with three of four possible pods populated.
// Edge/aggregation uplinks start at p8; downlinks start at p0.
module design #(parameter K=4, PODS=3);
    localparam H=K/2;
    wire [PODS*H*H-1:0] edge_up, agg_down, agg_up, core_down;
    genvar p,e,a,c;
    generate
        // This wrapper selects a 16-port product and splits it into two
        // eight-port banks. Larger radices need a different pinout wrapper.
        if (H > 8 || PODS > 16) begin : invalid_device_capacity
            rt_error_clos_exceeds_selected_device_ports fail();
        end
        for (p=0; p<PODS; p=p+1) begin : pods
            for (e=0; e<H; e=e+1) begin : edges
                wire [15:0] pin;
                rt_leaf16 edge(.p(pin));
                assign edge_up[(p*H+e)*H+:H] = pin[8+:H];
            end
            for (a=0; a<H; a=a+1) begin : aggregators
                wire [15:0] pin;
                rt_spine16 aggregation(.p(pin));
                assign agg_down[(p*H+a)*H+:H] = pin[0+:H];
                assign agg_up[(p*H+a)*H+:H] = pin[8+:H];
            end
        end
        for (c=0; c<H*H; c=c+1) begin : cores
            wire [15:0] pin;
            rt_spine16 core(.p(pin));
            assign core_down[c*PODS+:PODS] = pin[0+:PODS];
        end
    endgenerate
    rt_clos_links #(.K(K), .PODS(PODS), .LOCAL_LENGTH_MM(2000), .FABRIC_LENGTH_MM(8000))
        topology(.edge_up(edge_up), .agg_down(agg_down),
                 .agg_up(agg_up), .core_down(core_down));
endmodule
