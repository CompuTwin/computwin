// Full Cray T3E showcase original: 8x8x32 wrapped torus, 2,048 integrated
// CPU/router blades in 64 racks of 32 (eight rows of eight).
module design #(parameter D0=8, D1=8, D2=32, RACKS_PER_ROW=8);
    rt_t3e_datacenter #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) DC();
endmodule
