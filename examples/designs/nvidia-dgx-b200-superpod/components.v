// Inventory is explicit. No inferred CUDA, PCIe, NUMA or local NVLink topology.
(* rt_spec="nvidia.dgx_b200.system.v1" *)
module dgx_b200(inout wire [7:0] p);
    // p[i] serves guide GPU i. The spec remaps the printed OSFP labels to these rails.
    // System capacity is known independently of the 32 module capacities.
    b200_host_memory host_memory();
    genvar i;
    generate
        for (i=0; i<2; i=i+1) begin: pairs
            b200_xeon cpu();
            b200_nv_switch nv_switch();
            b200_boot boot();
            b200_bluefield dpu();
        end
        for (i=0; i<8; i=i+1) begin: accelerators
            b200_gpu gpu();
            b200_connectx adapter();
        end
        for (i=0; i<8; i=i+1) begin: cache
            b200_cache drive();
        end
        for (i=0; i<32; i=i+1) begin: memory
            b200_dimm dimm();
        end
    endgenerate
endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.xeon8570.v1" *) module b200_xeon; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.gpu.v1" *) module b200_gpu; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.nvswitch5.v1" *) module b200_nv_switch; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.cx7.v1" *) module b200_connectx; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.bluefield3.v1" *) module b200_bluefield; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.boot.v1" *) module b200_boot; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.cache.v1" *) module b200_cache; endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.dimm.v1" *) module b200_dimm; endmodule
(* blackbox, rt_spec="b200.ufm_ports.v1" *) module b200_ufm(inout wire [1:0] p); endmodule
(* blackbox, rt_spec="nvidia.dgx_b200.host_memory.v1" *) module b200_host_memory; endmodule

// Populate every dual-port OSFP in the compute fabric, including the last
// four cages with one live system-facing slice and one unused slice.
(* blackbox, rt_spec="b200.qm9700_leaf.v1" *) module b200_leaf(inout wire [63:0] p); endmodule
(* blackbox, rt_spec="b200.qm9700_spine.v1" *) module b200_spine(inout wire [63:0] p); endmodule
