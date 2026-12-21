// Full Cray XT5 Jaguar showcase original: authored 26x24x30 wrapped torus
// (18,720 routers), 18,688 endpoint blades then 32 router-only blades, in
// 390 racks of 48 (19 rows of 20 and a final row of 10).
module design #(parameter D0=26, D1=24, D2=30, ENDPOINTS=18688, RACKS_PER_ROW=20);
    rt_jaguar_datacenter #(.D0(D0), .D1(D1), .D2(D2), .ENDPOINTS(ENDPOINTS),
        .RACKS_PER_ROW(RACKS_PER_ROW)) DC();
endmodule
