// Native counterpart of examples/enterprise/enterprise_240kw_20racks_air.star (expected-invalid: see README.md).
module design #(parameter VARIANT=2);
    rt_structured_leaf_spine #(.VARIANT(VARIANT)) SITE();
endmodule
