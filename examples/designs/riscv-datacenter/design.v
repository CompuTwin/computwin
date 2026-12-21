// Default: 2 racks × 2 trays × 2 boards × 2 chips × 128 cores = 2048 cores.
// Small developer profile: set all four parameters to 1 (still 128 cores/chip).
module design #(parameter RACKS=2,TRAYS=2,BOARDS=2,CHIPS=2);
    rt_riscv_demo_datacenter #(.RACKS(RACKS),.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) DC();
endmodule
