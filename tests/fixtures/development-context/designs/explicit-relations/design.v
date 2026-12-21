// Two compute hosts, two ToR switches, and two spines with explicit internal and fabric relations.
module design;
    wire [7:0] tor_uplinks;
    wire [31:0] spine0, spine1;
    rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(1)) rack(.uplinks(tor_uplinks));
    rt_spine32 spine_a(.p(spine0));
    rt_spine32 spine_b(.p(spine1));
    rt_fiber #(.LENGTH_MM(4000)) up_a0(.a(tor_uplinks[0]), .b(spine0[0]));
    rt_fiber #(.LENGTH_MM(4000)) up_b0(.a(tor_uplinks[4]), .b(spine0[1]));
    rt_fiber #(.LENGTH_MM(4000)) up_a1(.a(tor_uplinks[1]), .b(spine1[0]));
    rt_fiber #(.LENGTH_MM(4000)) up_b1(.a(tor_uplinks[5]), .b(spine1[1]));
endmodule
