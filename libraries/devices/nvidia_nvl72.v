// Product-scoped NVLink inventory wrappers. Port ordinals are logical identities,
// not mechanical connector pins. See specifications/nvidia/README.md for unknowns.
(* blackbox, rt_spec="nvidia.gb200.gpu.v1" *)
module rt_gb200_gpu(inout wire [17:0] nvlink); endmodule
// Black-box leaf cell bound to spec `nvidia.gb300.gpu.v1`. Ports: inout [17:0] nvlink.
(* blackbox, rt_spec="nvidia.gb300.gpu.v1" *)
module rt_gb300_gpu(inout wire [17:0] nvlink); endmodule
// Black-box leaf cell bound to spec `nvidia.gb200.nvswitch.v1`. Ports:
// inout [71:0] nvlink.
(* blackbox, rt_spec="nvidia.gb200.nvswitch.v1" *)
module rt_gb200_nvswitch(inout wire [71:0] nvlink); endmodule
// Black-box leaf cell bound to spec `nvidia.gb300.nvswitch.v1`. Ports:
// inout [71:0] nvlink.
(* blackbox, rt_spec="nvidia.gb300.nvswitch.v1" *)
module rt_gb300_nvswitch(inout wire [71:0] nvlink); endmodule
// Black-box leaf cell bound to spec `nvidia.gb200.grace_cpu.v1`. Ports: none.
(* blackbox, rt_spec="nvidia.gb200.grace_cpu.v1" *)
module rt_gb200_grace_cpu; endmodule
// Black-box leaf cell bound to spec `nvidia.gb300.grace_cpu.v1`. Ports: none.
(* blackbox, rt_spec="nvidia.gb300.grace_cpu.v1" *)
module rt_gb300_grace_cpu; endmodule

// Composition bound to spec `nvidia.gb200.compute_tray.v1` instantiating rt_gb200_gpu,
// rt_gb200_grace_cpu. Ports: inout [71:0] nvlink.
(* rt_spec="nvidia.gb200.compute_tray.v1" *)
module rt_gb200_compute_tray(inout wire [71:0] nvlink);
    genvar g, c;
    generate
        for (g=0; g<4; g=g+1) begin: gpus
            rt_gb200_gpu chip(.nvlink(nvlink[g*18 +: 18]));
        end
        for (c=0; c<2; c=c+1) begin: cpus
            rt_gb200_grace_cpu chip();
        end
    endgenerate
endmodule

// Composition bound to spec `nvidia.gb300.compute_tray.v1` instantiating rt_gb300_gpu,
// rt_gb300_grace_cpu. Ports: inout [71:0] nvlink.
(* rt_spec="nvidia.gb300.compute_tray.v1" *)
module rt_gb300_compute_tray(inout wire [71:0] nvlink);
    genvar g, c;
    generate
        for (g=0; g<4; g=g+1) begin: gpus
            rt_gb300_gpu chip(.nvlink(nvlink[g*18 +: 18]));
        end
        for (c=0; c<2; c=c+1) begin: cpus
            rt_gb300_grace_cpu chip();
        end
    endgenerate
endmodule

// Composition bound to spec `nvidia.gb200.switch_tray.v1` instantiating
// rt_gb200_nvswitch. Ports: inout [143:0] nvlink.
(* rt_spec="nvidia.gb200.switch_tray.v1" *)
module rt_gb200_switch_tray(inout wire [143:0] nvlink);
    genvar a;
    generate for (a=0; a<2; a=a+1) begin: asics
        rt_gb200_nvswitch chip(.nvlink(nvlink[a*72 +: 72]));
    end endgenerate
endmodule

// Composition bound to spec `nvidia.gb300.switch_tray.v1` instantiating
// rt_gb300_nvswitch. Ports: inout [143:0] nvlink.
(* rt_spec="nvidia.gb300.switch_tray.v1" *)
module rt_gb300_switch_tray(inout wire [143:0] nvlink);
    genvar a;
    generate for (a=0; a<2; a=a+1) begin: asics
        rt_gb300_nvswitch chip(.nvlink(nvlink[a*72 +: 72]));
    end endgenerate
endmodule
