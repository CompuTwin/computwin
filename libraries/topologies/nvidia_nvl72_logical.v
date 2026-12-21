// Illustrative complete GPU-to-ASIC incidence, not NVIDIA mechanical wiring.
// Port ordinals select logical identities only. No cable/connector/length facts.
(* blackbox, rt_spec="illustrative.nvl72.incidence.v1" *)
module rt_nvl72_incidence(inout wire a, b); endmodule

// One logical NVL72 rack: 18 compute trays and 9 switch trays, with one
// incidence for each of the 72 GPUs and 18 NVLink ASICs. PRODUCT selects GB200
// (200) or GB300 (300) trays; any other value elaborates
// rt_error_nvl72_product_must_be_200_or_300.
(* rt_spec="illustrative.nvl72.rack.v1" *)
module rt_nvl72_logical_rack #(parameter PRODUCT = 200);
    wire [1295:0] gpu_ports, asic_ports;
    genvar c, s, g, a;
    generate
        if (PRODUCT != 200 && PRODUCT != 300) begin: invalid
            rt_error_nvl72_product_must_be_200_or_300 fail();
        end
        for (c=0; c<18; c=c+1) begin: computes
            if (PRODUCT == 200) begin: gb200
                rt_gb200_compute_tray tray(.nvlink(gpu_ports[c*72 +: 72]));
            end else begin: gb300
                rt_gb300_compute_tray tray(.nvlink(gpu_ports[c*72 +: 72]));
            end
        end
        for (s=0; s<9; s=s+1) begin: switches
            if (PRODUCT == 200) begin: gb200
                rt_gb200_switch_tray tray(.nvlink(asic_ports[s*144 +: 144]));
            end else begin: gb300
                rt_gb300_switch_tray tray(.nvlink(asic_ports[s*144 +: 144]));
            end
        end
        for (g=0; g<72; g=g+1) begin: gpus
            for (a=0; a<18; a=a+1) begin: asics
                rt_nvl72_incidence incidence(
                    .a(gpu_ports[g*18+a]),
                    .b(asic_ports[(a/2)*144+(a%2)*72+g]));
            end
        end
    endgenerate
endmodule
