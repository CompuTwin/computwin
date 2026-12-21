// Family: devices/riscv_datacenter.v
// Supported dimensions: RACKS, TRAYS, BOARDS and CHIPS each range from 1 to 2.
// Every chip has a fixed 16 by 8 mesh with 128 cores and 32 KiB per local bank.
// Counts, geometry and off-chip adapters are authored demo assumptions.
module rt_example_devices_riscv_datacenter;
    rt_riscv_demo_datacenter #(.RACKS(1), .TRAYS(1), .BOARDS(1), .CHIPS(1)) datacenter();
endmodule
