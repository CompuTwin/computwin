// Two compute hosts (one GPU-equipped, one CPU-only) in a rack with ToR switches and a spine.
module design;
    wire [7:0] tor_uplinks;
    wire [31:0] spine0;
    rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(1)) rack(.uplinks(tor_uplinks));
    rt_spine32 spine(.p(spine0));
    rt_fiber #(.LENGTH_MM(4000)) up_a(.a(tor_uplinks[0]), .b(spine0[0]));
    rt_fiber #(.LENGTH_MM(4000)) up_b(.a(tor_uplinks[4]), .b(spine0[1]));
endmodule
