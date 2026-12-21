// Eight single-port computers, two leaves, one spine, four parallel uplinks/leaf.
module design;
    wire [7:0] servers, leaf_uplinks;
    wire [15:0] leaf0, leaf1, spine_ports;
    rt_leaf16 leaf_a(.p(leaf0));
    rt_leaf16 leaf_b(.p(leaf1));
    rt_spine16 spine(.p(spine_ports));
    assign leaf_uplinks = {leaf1[11:8],leaf0[11:8]};
    genvar i;
    generate for (i=0; i<8; i=i+1) begin : hosts
        rt_server server(.uplink(servers[i]));
        if (i<4) begin : first_leaf
            rt_fiber #(.LENGTH_MM(2000)) cable(.a(servers[i]),.b(leaf0[i]));
        end else begin : second_leaf
            rt_fiber #(.LENGTH_MM(2000)) cable(.a(servers[i]),.b(leaf1[i-4]));
        end
    end endgenerate
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(1),.LINKS_PER_PAIR(4),.LENGTH_MM(8000)) fabric(
        .leaf_ports(leaf_uplinks),.spine_ports(spine_ports[7:0]));
endmodule
