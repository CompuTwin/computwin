// Family: devices/riscv_hall.v
// Supported dimensions: compute rack populations of 1/2 trays and 1/2 boards;
// CHIPS=1/2 retains fixed 128-core chips. Leaves36 and spines16 are authored capacities.
module rt_example_devices_riscv_hall;
    wire [35:0] network;
    rt_riscv_hall_leaf_rack rack(.network(network));
endmodule
