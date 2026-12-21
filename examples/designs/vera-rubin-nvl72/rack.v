// NVLink 6 logical incidence. One connection from each GPU to each ASIC.
// Logical indices are local identities, not backplane pins or CUDA ordinals.
(* rt_spec="vr.compute_rack.v1" *)
module vr_rack(inout wire [143:0] nic);
    // NVIDIA specifies aggregate LPDDR5x at rack scope. No DIMM sizes inferred.
    vr_host_memory host_memory();
    wire [2591:0] gpu_ports, asic_ports;
    genvar t, s, g, a;
    generate
        for (t=0; t<18; t=t+1) begin: hosts
            vr_tray node(.nic(nic[t*8+:8]), .nv(gpu_ports[t*144+:144]));
        end
        for (s=0; s<9; s=s+1) begin: switches
            vr_nv_tray tray(.nv(asic_ports[s*288+:288]));
        end
        for (g=0; g<72; g=g+1) begin: gpus
            for (a=0; a<36; a=a+1) begin: asics
                vr_incidence link(.a(gpu_ports[g*36+a]), .b(asic_ports[a*72+g]));
            end
        end
    endgenerate
endmodule

(* rt_spec="vr.compute_tray.v1" *)
module vr_tray(inout wire [7:0] nic, inout wire [143:0] nv);
    genvar i;
    generate
        for (i=0; i<2; i=i+1) begin: cpus
            vr_cpu chip();
        end
        for (i=0; i<4; i=i+1) begin: gpus
            vr_gpu chip(.nv(nv[i*36+:36]));
        end
        for (i=0; i<4; i=i+1) begin: modules
            vr_cx9 a(), b();
            vr_ssd drive();
        end
    endgenerate
    vr_dpu bluefield();
    vr_boot boot();
endmodule

(* rt_spec="vr.nv_tray.v1" *)
module vr_nv_tray(inout wire [287:0] nv);
    genvar a;
    generate for (a=0; a<4; a=a+1) begin: asics
        vr_asic chip(.nv(nv[a*72+:72]));
    end endgenerate
endmodule

(* rt_spec="vr.rubin.v1" *)
module vr_gpu(inout wire [35:0] nv);
    vr_die first(), second();
endmodule
(* blackbox, rt_spec="vr.rubin_die.v1" *) module vr_die; endmodule
(* blackbox, rt_spec="vr.vera.v1" *) module vr_cpu; endmodule
(* blackbox, rt_spec="vr.connectx9.v1" *) module vr_cx9; endmodule
(* blackbox, rt_spec="vr.bluefield4.v1" *) module vr_dpu; endmodule
(* blackbox, rt_spec="vr.boot.v1" *) module vr_boot; endmodule
(* blackbox, rt_spec="vr.ssd.v1" *) module vr_ssd; endmodule
(* blackbox, rt_spec="vr.nvswitch6.v1" *) module vr_asic(inout wire [71:0] nv); endmodule
(* blackbox, rt_spec="vr.incidence.v1" *) module vr_incidence(inout wire a,b); endmodule
(* blackbox, rt_spec="vr.lpddr5x.v1" *) module vr_host_memory; endmodule
