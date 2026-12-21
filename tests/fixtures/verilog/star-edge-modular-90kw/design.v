// Native counterpart of examples/edge/edge_modular_90kw.star (expected-invalid: see README.md).
module design #(parameter VARIANT=0);
    rt_structured_leaf_spine #(.VARIANT(VARIANT)) SITE();
endmodule
