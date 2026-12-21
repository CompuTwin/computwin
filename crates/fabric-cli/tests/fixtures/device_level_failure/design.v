module design;
    wire [7:0] up0, up1;
    wire [15:0] s0, s1;
    rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(0)) rack0(.uplinks(up0));
    rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(0)) rack1(.uplinks(up1));
    rt_spine16 spine_a(.p(s0));
    rt_spine16 spine_b(.p(s1));
    genvar i;
    generate for (i=0; i<8; i=i+1) begin : links
        if (i%2 == 0) begin : to_a
            rt_fiber #(.LENGTH_MM(8000)) r0(.a(up0[i]),.b(s0[i/2]));
            rt_fiber #(.LENGTH_MM(8000)) r1(.a(up1[i]),.b(s0[4+i/2]));
        end else begin : to_b
            rt_fiber #(.LENGTH_MM(8000)) r0(.a(up0[i]),.b(s1[i/2]));
            rt_fiber #(.LENGTH_MM(8000)) r1(.a(up1[i]),.b(s1[4+i/2]));
        end
    end endgenerate
endmodule
