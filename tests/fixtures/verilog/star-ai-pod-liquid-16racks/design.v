// Native counterpart of examples/reference/nvidia/gb200-nvl72/ai_pod_960kw_16racks_liquid.star (expected-invalid: see README.md).
module design #(parameter VARIANT=1);
    rt_structured_leaf_spine #(.VARIANT(VARIANT)) SITE();
endmodule
