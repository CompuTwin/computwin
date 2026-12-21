// Full Fugaku showcase original as authored: first three TofuD dimensions,
// 24x23x24 wrapped torus of 13,248 nodes in 276 authored 5U shelves (48
// computers and 48 routers each), 34 full 8-shelf racks and one 4-shelf rack.
module design #(parameter D0=24, D1=23, D2=24, RACKS_PER_ROW=7);
    rt_fugaku_datacenter #(.D0(D0), .D1(D1), .D2(D2), .RACKS_PER_ROW(RACKS_PER_ROW)) DC();
endmodule
