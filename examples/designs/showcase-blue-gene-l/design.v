// Full IBM Blue Gene/L showcase original: 32x32x64 wrapped torus, 65,536
// integrated CPU/router blades in 2,048 racks of 32 (64 rows of 32).
module design #(parameter D0=32, D1=32, D2=64, RACKS_PER_ROW=32);
    rt_bgl_datacenter #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) DC();
endmodule
