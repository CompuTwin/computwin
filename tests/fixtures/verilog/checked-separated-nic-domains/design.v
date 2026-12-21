module design;
    wire [15:0] ports_a, ports_b;
    wire [1:0] uplinks_a;
    wire [2:0] uplinks_b;
    rt_leaf16 leaf_a(.p(ports_a));
    rt_leaf16 leaf_b(.p(ports_b));
    genvar i;
    generate
        for (i=0; i<2; i=i+1) begin : blue
            rt_server server(.uplink(uplinks_a[i]));
            rt_fiber #(.LENGTH_MM(2000)) cable(.a(uplinks_a[i]), .b(ports_a[i]));
        end
        for (i=0; i<3; i=i+1) begin : green
            rt_server server(.uplink(uplinks_b[i]));
            rt_fiber #(.LENGTH_MM(3000)) cable(.a(uplinks_b[i]), .b(ports_b[i]));
        end
    endgenerate
endmodule
