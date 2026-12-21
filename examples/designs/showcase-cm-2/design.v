// Full CM-2 showcase original (examples/showcase/cm-2/cm2.intent.yaml), a configured
// CM-2-style corpus sketch rather than a historical BOM: a 12-dimensional hypercube of
// 4,096 topology nodes in a 64x64 grid, each one 42U rack with a 2U single-NIC endpoint
// and a 1U 14-port processor router. DIMENSIONS selects 1..12; others reject.
module design #(parameter DIMENSIONS=12);
    rt_cm2_datacenter #(.DIMENSIONS(DIMENSIONS)) DC();
endmodule
