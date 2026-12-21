module design;
    wire [15:0] ports;
    wire a, b;
    rt_leaf16 leaf(.p(ports));
    rt_server left(.uplink(a));
    rt_server right(.uplink(b));
    rt_fiber #(.LENGTH_MM(2000)) cable_a(.a(a), .b(ports[0]));
    rt_fiber #(.LENGTH_MM(3000)) cable_b(.a(b), .b(ports[1]));
endmodule
