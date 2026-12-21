// Family: topologies/riscv_mesh.v
// Supported dimensions: exactly 16 columns by 8 rows, 128 cores and local banks;
// this source-bound mesh has no population parameters or timing/rate assertions.
// The ingress is an authored discovery anchor for the stopped-chip host mux.
module rt_example_topologies_riscv_mesh;
    wire ingress;
    rt_riscv_mesh mesh(.ingress(ingress));
endmodule
