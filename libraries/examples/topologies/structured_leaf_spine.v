// Family: topologies/structured_leaf_spine.v
// Supported dimensions: VARIANT 0/1/2 selects edge/pod/enterprise from
// specifications/configured/structured-leaf-spine.json. MMR positions are
// 6/36/12, row positions 6/18/6; all other variant values are rejected.
// These are configured source dimensions, not vendor protocol/rate claims.
module rt_example_topologies_structured_leaf_spine;
    rt_structured_leaf_spine #(.VARIANT(0)) edge_site();
    rt_structured_leaf_spine #(.VARIANT(1)) pod_site();
    rt_structured_leaf_spine #(.VARIANT(2)) enterprise_site();
endmodule
