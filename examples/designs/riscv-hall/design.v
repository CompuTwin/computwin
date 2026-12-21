// Full: 4 rows x 8 compute racks x 2 trays x 2 boards x 2 chips x 128 cores.
// Developer tuple: ROWS=2, LEAVES=SPINES=TRAYS=BOARDS=CHIPS=1 (2048 cores).
module design #(parameter ROWS=4,LEAVES=2,SPINES=2,TRAYS=2,BOARDS=2,CHIPS=2);
    rt_riscv_hall_datacenter #(.ROWS(ROWS),.LEAVES(LEAVES),.SPINES(SPINES),.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) DC();
endmodule
