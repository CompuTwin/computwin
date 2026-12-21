// Family: topologies/lane_diversity_fanout.v
// Supported dimensions: PRODUCT 0 = 100G SFP LC duplex, 1 = 200G QSFP-DD MPO8.
// NIC n of every computer joins plane n. Each row has four 16-computer racks and
// two leaves per plane, and SPINES spines per plane stripe all row leaves
// round-robin. rt_fanout_datacenter rejects any other PRODUCT with
// rt_error_fanout_product_must_be_0_or_1; the inner modules, used directly, treat a
// value other than 1 as 0. The authored projects use
// NICS=16, ROWS=1 and PRODUCT=1, NICS=8, ROWS=2, SPINES=2; the example uses the
// second.
module rt_example_topologies_lane_diversity_fanout;
    rt_fanout_datacenter #(.PRODUCT(1), .NICS(8), .ROWS(2), .SPINES(2)) datacenter();
endmodule
