// Configured translation of examples/reference/nvidia/gb200-nvl72/ai_pod_960kw_16racks_liquid.
// Part identifiers are the original's opaque part references, not vendor product claims.
module design #(parameter RACKS=8,TRUNK_MM=20000);
    rt_gb200l_pod #(.RACKS(RACKS),.TRUNK_MM(TRUNK_MM)) POD();
endmodule
