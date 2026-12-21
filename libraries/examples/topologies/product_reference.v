// Family: topologies/product_reference.v
// Supported dimensions: fixed two-face wiring with host[1:0], leaf[3:0] and
// spine[1:0]. INFINIBAND selects InfiniBand fiber when nonzero and Ethernet
// fiber otherwise; there is no other parameter.
module rt_example_topologies_product_reference;
    wire [1:0] host, spine;
    wire [3:0] leaf;
    rt_product_reference_wiring #(.INFINIBAND(0)) wiring(.host(host), .leaf(leaf), .spine(spine));
endmodule
