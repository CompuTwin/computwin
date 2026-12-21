// Family: topologies/riscv_hall.v
// Supported dimensions: ROWS=2/3/4, LEAVES=1/2/4, SPINES=1/2/4;
// TRAYS, BOARDS and CHIPS=1/2, with eight compute racks per row and no ToR.
module rt_example_topologies_riscv_hall;
    rt_riscv_hall_datacenter #(.ROWS(2),.LEAVES(1),.SPINES(1),.TRAYS(1),.BOARDS(1),.CHIPS(1)) datacenter();
endmodule
