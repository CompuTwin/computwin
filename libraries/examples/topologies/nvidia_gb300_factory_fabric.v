// Family: topologies/nvidia_gb300_factory_fabric.v
// Supported dimensions: rt_gb300_factory_hall derives SU = ROWS*RACKS_PER_ROW, four
// leaves per SU, and DOWN = SU*72/SPINES spine downlinks. ROWS and RACKS_PER_ROW
// must be at least 1, the leaf count must divide by LEAVES_PER_RACK, SU*72 must
// divide by SPINES, and DOWN must be at most 128. Otherwise it elaborates
// rt_error_gb300_factory_population_must_divide_authored_tiers. The leaf and spine
// racks further accept only the populations in devices/nvidia_gb300_factory.v.
module rt_example_topologies_nvidia_gb300_factory_fabric;
    rt_gb300_factory_datacenter #(.ROWS(1), .RACKS_PER_ROW(2), .LEAVES_PER_RACK(4), .SPINES(2))
        datacenter();
endmodule
