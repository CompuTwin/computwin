// Three-tier folded Clos. K is a positive even switch radix; H = K/2.
// Up to K pods each contain H edge and H aggregation switches. H*H
// core switches connect corresponding aggregation positions across pods.
// Each bit denotes one complete physical attachment, not a serialized bit.
// Device wrappers choose which physical ports back these attachment vectors.
module rt_clos_links #(
    parameter K = 0, PODS = 0, LOCAL_LENGTH_MM = 0, FABRIC_LENGTH_MM = 0,
    parameter H = K/2
)(
    inout wire [PODS*H*H-1:0] edge_up,
    inout wire [PODS*H*H-1:0] agg_down,
    inout wire [PODS*H*H-1:0] agg_up,
    inout wire [H*H*PODS-1:0] core_down
);
    genvar pod, edge_index, agg, core;
    generate
        if (K < 2 || K%2 != 0 || H != K/2 || PODS < 1 || PODS > K ||
            LOCAL_LENGTH_MM <= 0 || FABRIC_LENGTH_MM <= 0) begin : invalid
            rt_error_invalid_clos_dimensions_or_length fail();
        end else begin : valid
            for (pod=0; pod<PODS; pod=pod+1) begin : pods
                for (edge_index=0; edge_index<H; edge_index=edge_index+1) begin : edges
                    for (agg=0; agg<H; agg=agg+1) begin : aggregators
                        rt_fiber #(.LENGTH_MM(LOCAL_LENGTH_MM)) cable(
                            .a(edge_up[(pod*H+edge_index)*H+agg]),
                            .b(agg_down[(pod*H+agg)*H+edge_index]));
                    end
                end
                for (agg=0; agg<H; agg=agg+1) begin : aggregators
                    for (core=0; core<H; core=core+1) begin : cores
                        rt_fiber #(.LENGTH_MM(FABRIC_LENGTH_MM)) cable(
                            .a(agg_up[(pod*H+agg)*H+core]),
                            .b(core_down[(agg*H+core)*PODS+pod]));
                    end
                end
            end
        end
    endgenerate
endmodule
